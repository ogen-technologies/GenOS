//! Trusted UI adapter: hardware coordinates -> presentation -> typed admin
//! intents. Application code has no route into this module or its policy access.
use crate::{arch::cpu::timer, console::Console};
use core::fmt::Write;
use gen_app_contract::{
    AppId, Resource, Rule,
    scene::{AppEvent, AppScene},
};
use gen_desktop::{account::Profile, catalog::Control, search};
use gen_hal::{DisplayDevice, InputEvent, Platform, TouchPhase, viewport::Viewport};
use gen_policy::{App, Mode};
use gen_shell::{Command, Key, Shell};
use gen_ui::{Effect, Phase, Renderer, Screen, UiState};

/// Public, already displayed identity metadata. Keep diagnostic formatting
/// allocation-free; never use this adapter for secret material.
struct PublicFingerprint<'a>(&'a [u8; 32]);
impl core::fmt::Display for PublicFingerprint<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}
pub enum SystemRequest {
    Power(gen_system::power::Request),
    System(gen_system::setup::Command),
    Lock(bool),
    Unlock,
    Permission(AppId, Resource, Rule),
    Kill(Resource, bool),
    Uninstall(AppId),
    AppEvent(AppId, AppEvent),
    Viewport(gen_ui::ViewportRequest),
    Scroll(gen_ui::ScrollRequest),
    Action(gen_app_contract::actions::Command),
    Emergency,
    Control(Control),
    Store(gen_app_contract::store::Intent, u64),
    FieldGrant(AppId, usize, bool),
    Desktop(Effect),
}
#[derive(Clone, Copy, Eq, PartialEq)]
struct SecurityStamp {
    revision: (u64, u64),
    forced_lock: u64,
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum CpuCover {
    None,
    Needed,
    Submitted,
}

static mut DRAW_COMMANDS: [gen_graphics::Command; gen_graphics::MAX_COMMANDS] =
    [gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
#[cfg(target_arch = "aarch64")]
static mut LOGICAL: [u32; gen_ui::PIXELS] = [0; gen_ui::PIXELS];
#[cfg(target_arch = "aarch64")]
static mut CACHE: [u32; gen_ui::CACHE_PIXELS] = [0; gen_ui::CACHE_PIXELS];
pub struct Interface {
    scene: gen_ui::gpu_scene::SceneRenderer,
    prepared_scene: Option<(gen_ui::gpu_scene::PreparedScene, u64)>,
    commands: &'static mut [gen_graphics::Command],
    gpu_ready: bool,
    gpu_palette: Option<gen_desktop::appearance::Palette>,
    cpu_composed: bool,
    cpu_composition_pending: bool,
    backend_name: &'static str,
    graphics: gen_graphics::supervisor::GraphicsSupervisor,
    presentation_pending: bool,
    gpu_visible_epoch: Option<u64>,
    inject_gpu_fault: bool,
    epoch: u64,
    security_revision: (u64, u64),
    visible_security_revision: (u64, u64),
    forced_lock_seen: u64,
    projection_epoch: u64,
    projection_locked: bool,
    cpu_cover: CpuCover,
    cpu_cover_done: Option<(u64, u64)>,
    cpu_submission: Option<SecurityStamp>,
    gpu_cover_epoch: Option<u64>,
    frame_stats: gen_graphics::telemetry::FrameStats,
    pacer: gen_graphics::pacing::FramePacer,
    quality: gen_graphics::pacing::AdaptiveQuality,
    graphics_mode: gen_system::graphics::Mode,
    energy_saver: bool,
    cpu_next_frame_us: u64,
    cpu_motion_due: Option<u64>,
    cpu_motion_rate: gen_graphics::pacing::CpuMotionRate,
    cpu_hz: u32,
    pending_frames: [Option<(gen_graphics::FrameToken, u64)>; 2],
    input_at: Option<u64>,
    pressure: bool,
    benchmark: Option<(u64, u64)>,
    stats_since: u64,
    next_status: u64,
    state: UiState,
    renderer: Renderer<'static>,
    pixels: &'static mut [u32],
    viewport: Viewport,
    render_total_us: u64,
    render_max_us: u64,
    request: Option<SystemRequest>,
    preferences_saved: Option<(u64, bool, bool)>,
    preferences_pending: Option<((u64, bool, bool), u64)>,
}
impl Interface {
    #[cfg(feature = "el0-selftest")]
    pub(crate) fn security_probe_prepare(&mut self, shell: &Shell) {
        self.unlocked();
        self.applied_projection(crate::service::epoch(), false);
        assert!(!self.state.session_covered());
        assert!(self.capture_security(shell).is_some());
        self.pixels.fill(0x005acafe);
    }
    #[cfg(feature = "el0-selftest")]
    pub(crate) fn security_probe_old_projection(&mut self, shell: &Shell) {
        assert!(self.capture_security(shell).is_none());
        assert!(self.observe_forced_lock());
        assert!(self.pixels.iter().all(|p| *p == 0));
        assert!(self.state.session_covered());
        assert!(self.capture_security(shell).is_none());
    }
    #[cfg(feature = "el0-selftest")]
    pub(crate) fn security_probe_restricted_projection(&mut self, shell: &Shell) {
        assert!(self.state.session_covered());
        assert!(self.capture_security(shell).is_some());
        self.unlocked();
        assert!(
            self.capture_security(shell).is_none(),
            "Unlocked alone cannot authorize pixels"
        );
        self.unlock_prompt();
    }
    #[cfg(feature = "el0-selftest")]
    pub(crate) fn security_probe_unlock_pending(&self) {
        assert!(
            self.state.session_covered(),
            "Unlocked must wait for its exact projection"
        );
    }
    #[cfg(feature = "el0-selftest")]
    pub(crate) fn security_probe_unlock_complete(&self, shell: &Shell) {
        assert!(!self.state.session_covered());
        assert!(!shell.policy().locked());
        assert!(self.projection_epoch > crate::service::forced_lock_epoch());
        assert!(self.capture_security(shell).is_some());
    }
    pub fn applied_projection(&mut self, epoch: u64, locked: bool) {
        if epoch == crate::service::epoch() {
            self.projection_epoch = epoch;
            self.projection_locked = locked;
        }
    }
    /// This is independent of the event queue: service cleanup can be
    /// preempted after publishing its fault but before sending a projection.
    pub fn observe_forced_lock(&mut self) -> bool {
        let forced = crate::service::forced_lock_epoch();
        if forced <= self.forced_lock_seen {
            return false;
        }
        self.forced_lock_seen = forced;
        self.revoke_private_content();
        self.unlock_prompt();
        self.renderer.retire_private_pixels();
        self.pixels.fill(0);
        if self.cpu_cover == CpuCover::None {
            self.cpu_cover = CpuCover::Needed;
        }
        self.input_at = None;
        self.request = None;
        self.benchmark = None;
        true
    }
    fn projection_ready(&self) -> bool {
        let forced = crate::service::forced_lock_epoch();
        forced == 0
            || (self.projection_epoch >= forced
                && (self.state.session_covered()
                    || (!self.projection_locked && self.projection_epoch > forced)))
    }
    fn capture_security(&self, shell: &Shell) -> Option<SecurityStamp> {
        let stamp = SecurityStamp {
            forced_lock: crate::service::forced_lock_epoch(),
            revision: Self::security_key(shell),
        };
        self.security_current(stamp, shell).then_some(stamp)
    }
    fn security_current(&self, stamp: SecurityStamp, shell: &Shell) -> bool {
        self.projection_ready()
            && stamp.forced_lock == crate::service::forced_lock_epoch()
            && stamp.revision == Self::security_key(shell)
    }
    /// An already submitted CPU scanout cannot be recalled. Wait for its
    /// reader, then submit an ordered public cover before reusing that buffer.
    fn progress_cpu_cover<D: DisplayDevice>(&mut self, display: &mut D, shell: &Shell) -> bool {
        if self.cpu_cover == CpuCover::None {
            return false;
        }
        display.set_power(gen_hal::display::Power {
            on: false,
            brightness: 0,
        });
        if !display.cpu_available() {
            timer::schedule_frame(Some(timer::microseconds().saturating_add(1000)));
            return true;
        }
        if self.cpu_cover == CpuCover::Submitted {
            self.cpu_cover = CpuCover::None;
            self.cpu_cover_done = Some(Self::security_key(shell));
            return false;
        }
        display.surface().pixels().fill(0);
        display.present_cover(true);
        self.cpu_cover = if display.cpu_available() {
            CpuCover::None
        } else {
            CpuCover::Submitted
        };
        if self.cpu_cover == CpuCover::None {
            self.cpu_cover_done = Some(Self::security_key(shell));
        }
        self.state.invalidate();
        timer::schedule_frame(Some(timer::microseconds().saturating_add(1000)));
        true
    }
    fn reject_cpu_frame<D: DisplayDevice>(&mut self, display: &mut D, shell: &Shell) {
        self.observe_forced_lock();
        self.renderer.retire_private_pixels();
        self.pixels.fill(0);
        self.prepared_scene = None;
        self.commands.fill(gen_graphics::Command::EMPTY);
        self.scene.invalidate();
        self.visible_security_revision = (u64::MAX, u64::MAX);
        self.cpu_submission = None;
        if self.cpu_cover == CpuCover::None
            && self.cpu_cover_done != Some(Self::security_key(shell))
        {
            self.cpu_cover = CpuCover::Needed;
        }
        self.progress_cpu_cover(display, shell);
    }
    fn security_key(shell: &Shell) -> (u64, u64) {
        // The service cancels access independently of private-pixel retirement.
        // Only revocatory intents and Policy privacy changes retire graphics;
        // audit, focus and controls with no issued resource update content.
        (
            crate::service::display_epoch(),
            shell.policy().privacy_revision(),
        )
    }
    fn retire_gpu_frame(
        &mut self,
        gpu: &mut dyn gen_graphics::GraphicsBackend,
        shell: &Shell,
    ) -> Result<(), gen_graphics::GraphicsError> {
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or(gen_graphics::GraphicsError::Capacity)?;
        gpu.invalidate(self.epoch)?;
        self.state.retire_vector_pixels(timer::milliseconds());
        self.renderer.retire_private_pixels();
        self.pixels.fill(0);
        self.cpu_composed = false;
        self.cpu_composition_pending = false;
        self.security_revision = Self::security_key(shell);
        self.gpu_visible_epoch = None;
        self.gpu_cover_epoch = None;
        self.commands.fill(gen_graphics::Command::EMPTY);
        self.scene.invalidate();
        self.prepared_scene = None;
        self.state.invalidate();
        self.pending_frames = [None; 2];
        Ok(())
    }
    fn gpu_security_cover(
        &mut self,
        gpu: &mut dyn gen_graphics::GraphicsBackend,
    ) -> Result<(), gen_graphics::GraphicsError> {
        if self.gpu_cover_epoch != Some(self.epoch) && gpu.available()? {
            // Retirement queued the zero atlas in the existing vector staging
            // owner. Upload it before the public cover, preserving reader fences.
            if let Some(pixels) = self.state.vector_staging() {
                match gpu.upload(gen_graphics::ImageUpload {
                    id: gen_graphics::ImageId::VECTOR,
                    width: 256,
                    height: 128,
                    logical_width: 256,
                    logical_height: 128,
                    pixels: gen_graphics::ImagePixels::Rgba(pixels),
                    glyphs: None,
                }) {
                    Ok(()) => {
                        self.state.publish_vectors(timer::milliseconds());
                    }
                    Err(gen_graphics::GraphicsError::Busy) => {
                        timer::schedule_frame(Some(
                            timer::microseconds().saturating_add(self.pacer.period_us()),
                        ));
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                }
            }
            let mut frame = gen_graphics::SceneFrame::new(self.commands, self.epoch);
            gen_ui::gpu_scene::record_security_cover(&mut frame);
            match gpu.submit(&frame) {
                Ok(token) => {
                    self.gpu_cover_epoch = Some(self.epoch);
                    if let Some(slot) = self.pending_frames.iter_mut().find(|slot| slot.is_none()) {
                        *slot = Some((token, timer::microseconds()));
                    }
                }
                Err(gen_graphics::GraphicsError::Busy) => {}
                Err(error) => return Err(error),
            }
        }
        timer::schedule_frame(
            if self.gpu_visible_epoch == Some(self.epoch)
                && self.gpu_cover_epoch == Some(self.epoch)
            {
                None
            } else {
                Some(timer::microseconds().saturating_add(self.pacer.period_us()))
            },
        );
        Ok(())
    }
    fn refresh_status(&mut self, now: u64) {
        if now >= self.next_status {
            let mut status = crate::platform::Active::status();
            let stats = &self.frame_stats;
            if stats.submit.count > 0 {
                status.cpu_frame = Some(gen_hal::status::CpuFrameStats {
                    samples: stats.submit.count,
                    timing: gen_hal::status::FrameTiming {
                        render_us: stats.prepare.mean(),
                        scale_us: stats.transfer.mean(),
                        present_us: stats.submit.mean(),
                    },
                });
            }
            self.state.set_status(status);
            self.next_status = now.saturating_add(1000);
        }
    }
    fn stage_presentation_vectors(
        &mut self,
        gpu: &mut dyn gen_graphics::GraphicsBackend,
        now: u64,
        cold: bool,
    ) -> Result<(), gen_graphics::GraphicsError> {
        use gen_graphics::{ImageId, ImagePixels, ImageUpload};
        if cold {
            if let Some(pixels) = self.state.vector_pixels() {
                gpu.upload(ImageUpload {
                    id: ImageId::VECTOR,
                    width: 256,
                    height: 128,
                    logical_width: 256,
                    logical_height: 128,
                    pixels: ImagePixels::Rgba(pixels),
                    glyphs: None,
                })?;
            }
            for (id, pixels) in self.state.presentation_vector_pixels() {
                gpu.upload(ImageUpload {
                    id,
                    width: 256,
                    height: 128,
                    logical_width: 256,
                    logical_height: 128,
                    pixels: ImagePixels::Rgba(pixels),
                    glyphs: None,
                })?;
            }
        }
        let mut committed = [ImageId::OUTPUT; gen_app_contract::PRESENTATION_CAPACITY];
        let mut count = 0;
        for (id, pixels) in self.state.presentation_vector_staging() {
            match gpu.upload(ImageUpload {
                id,
                width: 256,
                height: 128,
                logical_width: 256,
                logical_height: 128,
                pixels: ImagePixels::Rgba(pixels),
                glyphs: None,
            }) {
                Ok(()) => {
                    committed[count] = id;
                    count += 1;
                }
                Err(gen_graphics::GraphicsError::Busy) => {}
                Err(error) => return Err(error),
            }
        }
        for id in committed[..count].iter().copied() {
            if self.state.publish_presentation_vector(id, now) {
                self.prepared_scene = None;
            }
        }
        Ok(())
    }
    fn refresh_gpu_cpu(
        &mut self,
        gpu: &mut dyn gen_graphics::GraphicsBackend,
        shell: &Shell,
        stamp: SecurityStamp,
        now: u64,
    ) -> Result<(), gen_graphics::GraphicsError> {
        if !gpu.cpu_composition_supported() {
            return Err(gen_graphics::GraphicsError::Unsupported);
        }
        if self.pending_frames.iter().any(Option::is_some) || !gpu.available()? {
            self.pressure = true;
            timer::schedule_frame(Some(timer::microseconds().saturating_add(1000)));
            return Ok(());
        }
        if !self.cpu_composed {
            // The CPU source is invalid after GPU-only composition. This is a
            // real ownership transition, not a redraw to conceal backpressure.
            self.renderer.invalidate_scene_cache();
            self.scene.invalidate();
            self.prepared_scene = None;
        }
        self.state.prepare_vectors(now);
        for id in gen_graphics::ImageId::PRESENTATION_BASE
            ..gen_graphics::ImageId::PRESENTATION_BASE + gen_graphics::ImageId::PRESENTATION_COUNT
        {
            self.state
                .publish_presentation_vector(gen_graphics::ImageId(id), now);
        }
        self.state.publish_vectors(now);
        let began = timer::microseconds();
        let kernel = crate::arch::cpu::scaler::Kernel::detect();
        let changed = self
            .renderer
            .render_frame_with_kernel(self.pixels, &mut self.state, shell, now, &kernel)
            .is_some();
        self.cpu_composed = true;
        self.cpu_composition_pending |= changed;
        if !self.security_current(stamp, shell) {
            self.observe_forced_lock();
            self.retire_gpu_frame(gpu, shell)?;
            return self.gpu_security_cover(gpu);
        }
        if !self.cpu_composition_pending {
            return Ok(());
        }
        let prepared = timer::microseconds();
        let token = match gpu.submit_cpu(gen_graphics::CpuFrame {
            pixels: self.pixels,
            width: gen_ui::WIDTH as u32,
            height: gen_ui::HEIGHT as u32,
            epoch: self.epoch,
        }) {
            Ok(token) => token,
            Err(gen_graphics::GraphicsError::Busy) => {
                self.pressure = true;
                timer::schedule_frame(Some(timer::microseconds().saturating_add(1000)));
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        if !self.security_current(stamp, shell) {
            self.observe_forced_lock();
            self.retire_gpu_frame(gpu, shell)?;
            return self.gpu_security_cover(gpu);
        }
        self.cpu_composition_pending = false;
        let submitted = timer::microseconds();
        self.frame_stats
            .prepare
            .record(prepared.saturating_sub(began));
        self.frame_stats
            .submit
            .record(submitted.saturating_sub(prepared));
        if let Some(input) = self.input_at.take() {
            self.frame_stats
                .input_to_submit
                .record(submitted.saturating_sub(input));
        }
        if let Some(slot) = self.pending_frames.iter_mut().find(|p| p.is_none()) {
            *slot = Some((token, submitted));
        }
        self.pacer.submitted(submitted);
        timer::schedule_frame(Some(self.pacer.deadline_us()));
        Ok(())
    }
    fn refresh_gpu<D: DisplayDevice>(
        &mut self,
        gpu: &mut dyn gen_graphics::GraphicsBackend,
        shell: &Shell,
        draw: bool,
    ) -> Result<(), gen_graphics::GraphicsError> {
        use gen_graphics::{ImageId, ImagePixels, ImageUpload, SceneFrame};
        if !self.gpu_ready {
            if !draw {
                // Cold asset staging is composition work; a short hardware
                // exchange keeps its deadline before this large upload.
                return Ok(());
            }
            self.renderer
                .prepare_wallpaper(self.state.desktop().appearance().wallpaper);
            let capabilities = gpu.capabilities();
            let fixed = const {
                match D::FIXED_EXTENT {
                    Some(extent) => Some(gen_ui::gpu_assets::for_extent(extent)),
                    None => None,
                }
            };
            let (atlas, (size, pixels)) = fixed.unwrap_or_else(|| {
                (
                    gen_ui::gpu_assets::FontAtlas::for_width(self.viewport.width, gen_ui::WIDTH),
                    gen_ui::gpu_assets::logo(self.viewport.width, gen_ui::WIDTH),
                )
            });
            gpu.upload(ImageUpload {
                id: ImageId::WALLPAPER,
                width: gen_ui::WIDTH as u32,
                height: gen_ui::HEIGHT as u32,
                logical_width: gen_ui::WIDTH as u32,
                logical_height: gen_ui::HEIGHT as u32,
                pixels: ImagePixels::Xrgb(self.renderer.wallpaper_pixels()),
                glyphs: None,
            })?;
            gpu.upload(ImageUpload {
                id: ImageId::FONT,
                width: atlas.width,
                height: atlas.height,
                logical_width: atlas.width,
                logical_height: atlas.height,
                pixels: ImagePixels::AlphaRuns(atlas.pixels),
                glyphs: Some(atlas.mapping()),
            })?;
            gpu.upload(ImageUpload {
                id: ImageId::LOGO,
                width: size,
                height: size,
                logical_width: 28,
                logical_height: 28,
                pixels: ImagePixels::Rgba(pixels),
                glyphs: None,
            })?;
            if let Some(pixels) = self.state.vector_pixels() {
                gpu.upload(ImageUpload {
                    id: ImageId::VECTOR,
                    width: 256,
                    height: 128,
                    logical_width: 256,
                    logical_height: 128,
                    pixels: ImagePixels::Rgba(pixels),
                    glyphs: None,
                })?;
            }
            self.stage_presentation_vectors(gpu, timer::milliseconds(), true)?;
            self.gpu_ready = true;
            self.gpu_palette = Some(self.renderer.wallpaper_palette());
            self.backend_name = capabilities.backend;
            let _ = writeln!(
                Console,
                "GRAPHICS: {} / {}x{} / target=120 / presentation_feedback={}",
                capabilities.backend,
                capabilities.width,
                capabilities.height,
                capabilities.presentation_feedback
            );
        }
        let now_us = timer::microseconds();
        let now = now_us / 1000;
        self.observe_forced_lock();
        if Self::security_key(shell) != self.security_revision {
            self.retire_gpu_frame(gpu, shell)?;
        }
        while let Some(token) = gpu.completed()? {
            if token.epoch == self.epoch {
                self.gpu_visible_epoch = Some(self.epoch);
                self.visible_security_revision = self.security_revision;
            }
            if let Some(pending) = self
                .pending_frames
                .iter_mut()
                .find(|pending| pending.is_some_and(|(t, _)| t == token))
            {
                let (_, start) = pending.take().expect("matching frame");
                self.frame_stats
                    .completion
                    .record(now_us.saturating_sub(start));
            }
        }
        let Some(stamp) = self.capture_security(shell) else {
            return self.gpu_security_cover(gpu);
        };
        if !draw {
            // A charger exchange defers scene preparation, not GPU fences or
            // display IRQ consumption. Those already-owned operations must
            // continue at their independent presentation deadline.
            timer::schedule_frame(None);
            return Ok(());
        }
        self.refresh_status(now);
        self.state.sync_applications(shell);
        let palette = self.state.desktop().appearance().wallpaper;
        if self.gpu_palette != Some(palette) {
            // Asset replacement waits for outstanding readers; never overwrite
            // a texture still owned by a submitted frame or reset the GPU.
            if self.pending_frames.iter().any(Option::is_some) || !gpu.available()? {
                self.pressure = true;
                timer::schedule_frame(Some(now_us.saturating_add(self.pacer.period_us())));
                return Ok(());
            }
            self.renderer.prepare_wallpaper(palette);
            match gpu.upload(ImageUpload {
                id: ImageId::WALLPAPER,
                width: gen_ui::WIDTH as u32,
                height: gen_ui::HEIGHT as u32,
                logical_width: gen_ui::WIDTH as u32,
                logical_height: gen_ui::HEIGHT as u32,
                pixels: ImagePixels::Xrgb(self.renderer.wallpaper_pixels()),
                glyphs: None,
            }) {
                Ok(()) => {
                    self.gpu_palette = Some(palette);
                    self.prepared_scene = None;
                }
                Err(gen_graphics::GraphicsError::Busy) => {
                    timer::schedule_frame(Some(now_us.saturating_add(self.pacer.period_us())));
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
        }
        self.state.prepare_vectors(now);
        self.stage_presentation_vectors(gpu, now, false)?;
        if self.state.window_mode() != gen_desktop::windows::Mode::Windowed
            && let Some(pixels) = self.state.vector_staging()
        {
            match gpu.upload(ImageUpload {
                id: ImageId::VECTOR,
                width: 256,
                height: 128,
                logical_width: 256,
                logical_height: 128,
                pixels: ImagePixels::Rgba(pixels),
                glyphs: None,
            }) {
                Ok(()) => {
                    self.state.publish_vectors(now);
                    self.prepared_scene = None;
                }
                Err(gen_graphics::GraphicsError::Busy) => {}
                Err(e) => return Err(e),
            }
        }
        let active = self.state.animating(now) || self.state.interacting();
        timer::set_ui_active(active);
        timer::set_motion_hz(self.pacer.hz());
        if !self.state.needs_frame_at_interval(now, 1) && !self.cpu_composition_pending {
            if !active {
                self.pacer.idle();
                self.quality.pause();
                self.pressure = false;
                timer::schedule_frame(
                    self.state
                        .presentation_deadline()
                        .map(|t| t.saturating_mul(1000)),
                );
            }
            return Ok(());
        }
        if !self.pacer.ready(now_us) {
            timer::schedule_frame(Some(self.pacer.deadline_us()));
            return Ok(());
        }
        let available = gpu.available()?;
        if self.state.window_mode() == gen_desktop::windows::Mode::Windowed
            && !self.state.desktop_gpu_fits(shell, now)
        {
            return self.refresh_gpu_cpu(gpu, shell, stamp, now);
        }
        if self.cpu_composed {
            if !available || self.pending_frames.iter().any(Option::is_some) {
                self.pressure = true;
                timer::schedule_frame(Some(timer::microseconds().saturating_add(1000)));
                return Ok(());
            }
            // CPU composition may have published new per-window SVG pixels
            // without uploading a GPU atlas. Restore every retained owner
            // before admitting the first GPU scene after that transition.
            match self.stage_presentation_vectors(gpu, now, true) {
                Ok(()) => {}
                Err(gen_graphics::GraphicsError::Busy) => {
                    self.pressure = true;
                    timer::schedule_frame(Some(timer::microseconds().saturating_add(1000)));
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
            self.scene.invalidate();
            self.prepared_scene = None;
            self.cpu_composed = false;
            self.cpu_composition_pending = false;
        }
        let divisor = self.quality.quality.divisor();
        // Keep one recording during backpressure. Once its output is available,
        // obsolete input/content or an aged animation is recomposed before use.
        // Waiting never reserves a second arena or advances committed caches.
        if available
            && self.prepared_scene.as_ref().is_some_and(|(scene, _)| {
                !scene.current(&self.state, shell, self.epoch, divisor)
                    || (active
                        && now.saturating_sub(scene.recorded_at).saturating_mul(1000)
                            > self.pacer.period_us())
            })
        {
            self.prepared_scene = None;
            self.frame_stats.discarded_preparations += 1;
        }
        let start = timer::microseconds();
        if available && active && self.pacer.deadline_us() != 0 {
            self.frame_stats
                .lateness
                .record(start.saturating_sub(self.pacer.deadline_us()));
        }
        if self.prepared_scene.is_none() {
            let mut frame = SceneFrame::new(self.commands, self.epoch);
            let scene = self
                .scene
                .prepare(&mut frame, &mut self.state, shell, now, divisor)?;
            let cost = timer::microseconds().saturating_sub(start);
            self.frame_stats.prepare.record(cost);
            self.prepared_scene = Some((scene, cost));
            if !available {
                self.frame_stats.overlapped_preparations += 1;
            }
        }
        if !available {
            self.pressure = true;
            self.frame_stats.backpressure += 1;
            return Ok(());
        }
        if !self.security_current(stamp, shell) {
            self.observe_forced_lock();
            self.retire_gpu_frame(gpu, shell)?;
            return self.gpu_security_cover(gpu);
        }
        let (scene, preparation_us) = self.prepared_scene.as_ref().expect("prepared scene");
        let preparation_us = *preparation_us;
        let frame = SceneFrame::recorded(self.commands, scene.commands, self.epoch)?;
        let token = match gpu.submit(&frame) {
            Ok(token) => token,
            Err(gen_graphics::GraphicsError::Busy) => {
                self.frame_stats.backpressure += 1;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        if !self.security_current(stamp, shell) {
            self.observe_forced_lock();
            self.retire_gpu_frame(gpu, shell)?;
            return self.gpu_security_cover(gpu);
        }
        let submitted = timer::microseconds();
        // This is the sole commit point. A Busy return retained both the
        // recording and its still-uncommitted private erasure obligations.
        let (scene, _) = self.prepared_scene.take().expect("submitted recording");
        self.frame_stats.record_work(scene.work);
        self.frame_stats
            .prepared_age
            .record(now.saturating_sub(scene.recorded_at).saturating_mul(1000));
        scene.commit(&mut self.scene, &mut self.state);
        self.frame_stats
            .accounting
            .record(timer::microseconds().saturating_sub(submitted));
        let cost = gpu.submission_cost();
        self.frame_stats.encode.record(cost.encode_us);
        self.frame_stats.transfer.record(cost.transfer_us);
        self.frame_stats.submit.record(cost.queue_us);
        self.frame_stats.transport_requests += u64::from(cost.requests);
        self.frame_stats.transport_notifications += u64::from(cost.notifications);
        if let Some(input) = self.input_at.take() {
            self.frame_stats
                .input_to_submit
                .record(submitted.saturating_sub(input));
        }
        if let Some(pending) = self.pending_frames.iter_mut().find(|p| p.is_none()) {
            *pending = Some((token, submitted));
        }
        let work = preparation_us
            .saturating_add(cost.encode_us)
            .saturating_add(cost.transfer_us)
            .saturating_add(cost.queue_us)
            .max(if core::mem::take(&mut self.pressure) {
                self.pacer.period_us() + 1
            } else {
                0
            });
        if active && self.quality.sample(submitted, work) {
            self.scene.invalidate();
            self.prepared_scene = None;
            self.pacer.set_hz(self.quality.hz, submitted);
        }
        self.pacer.submitted(submitted);
        timer::schedule_frame(Some(self.pacer.deadline_us()));
        Ok(())
    }
    /// # Safety
    /// Once, on the sole supervisor CPU after BSS/MMU initialization. No handler
    /// accesses the caches; all references stay owned by this single instance.
    #[inline(never)]
    pub unsafe fn new(width: usize, height: usize) -> alloc::boxed::Box<Self> {
        // SAFETY: this is the unique UI constructor, after BSP mappings. The
        // optional reservations are disjoint from all service and EL0 memory.
        if let Some(region) =
            unsafe { <crate::platform::Active as Platform>::presentation_memory() }
        {
            unsafe {
                crate::heap::init_presentation(region);
            }
        }
        let _allocation_scope = crate::heap::presentation_scope();
        let (cache, pixels) = if let Some(memory) =
            unsafe { <crate::platform::Active as Platform>::compositor_memory() }
        {
            assert!(
                memory.len() >= gen_ui::PIXELS + gen_ui::CACHE_PIXELS,
                "BSP compositor reservation too small"
            );
            let (pixels, tail) = memory.split_at_mut(gen_ui::PIXELS);
            (&mut tail[..gen_ui::CACHE_PIXELS], pixels)
        } else {
            #[cfg(target_arch = "x86_64")]
            panic!("PC BSP must provide its admitted compositor arena");
            #[cfg(target_arch = "aarch64")]
            unsafe {
                (
                    core::slice::from_raw_parts_mut(
                        (&raw mut CACHE).cast::<u32>(),
                        gen_ui::CACHE_PIXELS,
                    ),
                    core::slice::from_raw_parts_mut(
                        (&raw mut LOGICAL).cast::<u32>(),
                        gen_ui::PIXELS,
                    ),
                )
            }
        };
        let mut interface = Self {
            scene: gen_ui::gpu_scene::SceneRenderer::default(),
            prepared_scene: None,
            commands: unsafe {
                core::slice::from_raw_parts_mut(
                    (&raw mut DRAW_COMMANDS).cast::<gen_graphics::Command>(),
                    gen_graphics::MAX_COMMANDS,
                )
            },
            gpu_ready: false,
            gpu_palette: None,
            cpu_composed: false,
            cpu_composition_pending: false,
            backend_name: crate::platform::Display::CPU_BACKEND_NAME,
            graphics: gen_graphics::supervisor::GraphicsSupervisor::new(),
            presentation_pending: false,
            gpu_visible_epoch: None,
            inject_gpu_fault: false,
            epoch: 0,
            security_revision: (0, 0),
            visible_security_revision: (u64::MAX, u64::MAX),
            forced_lock_seen: 0,
            projection_epoch: crate::service::epoch(),
            projection_locked: true,
            cpu_cover: CpuCover::None,
            cpu_cover_done: None,
            cpu_submission: None,
            gpu_cover_epoch: None,
            frame_stats: Default::default(),
            pacer: gen_graphics::pacing::FramePacer::new(120),
            quality: Default::default(),
            graphics_mode: gen_system::graphics::Mode::Maximum,
            energy_saver: false,
            cpu_next_frame_us: 0,
            cpu_motion_due: None,
            cpu_motion_rate: Default::default(),
            cpu_hz: 60,
            pending_frames: [None; 2],
            input_at: None,
            pressure: false,
            benchmark: None,
            stats_since: timer::microseconds(),
            next_status: 0,
            state: UiState::new(),
            renderer: Renderer::new(cache).expect("fixed UI cache"),
            pixels,
            viewport: Viewport::fit(width, height, gen_ui::WIDTH, gen_ui::HEIGHT)
                .expect("display geometry"),
            render_total_us: 0,
            render_max_us: 0,
            request: None,
            preferences_saved: None,
            preferences_pending: None,
        };
        interface
            .state
            .set_power_capabilities(crate::platform::Active::power_capabilities());
        if crate::platform::Active::windowed_workspace() {
            interface
                .state
                .set_window_mode(gen_desktop::windows::Mode::Windowed, 0);
        }
        interface.display_report();
        if let Some((used, free)) = crate::heap::presentation_usage() {
            let _ = writeln!(Console, "PRESENTATION_HEAP used={used} free={free}");
        }
        alloc::boxed::Box::new(interface)
    }
    fn display_report(&self) {
        let config = gen_hal::display::ACTIVE;
        let viewport = &self.viewport;
        let _ = writeln!(
            Console,
            "DISPLAY_CONFIG physical={}x{} logical={}x{} viewport={},{},{}x{} scale_milli={} layout={:?} framebuffer_bytes={} dma_bytes={} compositor_bytes={}",
            config.width,
            config.height,
            gen_ui::WIDTH,
            gen_ui::HEIGHT,
            viewport.left,
            viewport.top,
            viewport.width,
            viewport.height,
            viewport.width * 1000 / gen_ui::WIDTH,
            config.layout,
            config.framebuffer_bytes(),
            crate::platform::Active::MEMORY.dma.size,
            (gen_ui::PIXELS + gen_ui::CACHE_PIXELS) * 4
        );
    }
    fn benchmark_tick(&mut self, shell: &Shell) {
        let Some((start, last)) = self.benchmark else {
            return;
        };
        let now = timer::milliseconds();
        if now == last {
            return;
        }
        if now.saturating_sub(start) >= 10_000 {
            self.state
                .pointer(400, gen_ui::HEIGHT as i32 / 2, Phase::Cancel, shell, now);
            self.benchmark = None;
            let _ = writeln!(Console, "GRAPHICS_BENCH_DONE");
            return;
        }
        let phase = (now - start) % 1600;
        let progress = if phase < 800 { phase } else { 1600 - phase };
        let x = 440 - (progress * 400 / 800) as i32;
        self.state.pointer(
            x,
            gen_ui::HEIGHT as i32 / 2,
            if last == 0 { Phase::Down } else { Phase::Move },
            shell,
            now,
        );
        self.input_at.get_or_insert_with(timer::microseconds);
        self.benchmark = Some((start, now));
    }
    pub fn refresh<D: DisplayDevice>(&mut self, display: &mut D, shell: &Shell) {
        self.refresh_inner(display, shell, true);
    }
    pub fn terminal_poll(
        &mut self,
        epoch: u64,
        submit: impl FnMut(
            alloc::boxed::Box<gen_system::terminal::Request>,
            gen_system::terminal::Environment,
        ) -> bool,
    ) {
        self.state
            .terminal_poll(epoch, self.gpu_ready, submit, timer::milliseconds());
    }
    pub fn terminal_reply(
        &mut self,
        ticket: gen_system::terminal::Ticket,
        reply: gen_system::terminal::Response,
        value: &str,
    ) {
        self.state
            .terminal_reply(ticket, reply, value, timer::milliseconds());
    }
    pub fn energy_saver(&self) -> bool {
        self.state.energy_saver()
    }
    pub fn security_frame_pending(&self, shell: &Shell) -> bool {
        !self.projection_ready()
            || self.visible_security_revision != Self::security_key(shell)
            || self.cpu_cover != CpuCover::None
            || self.request.is_some()
    }
    /// Continue bounded device recovery without starting another composition.
    /// A pending revocation is darkened immediately while the existing cache
    /// invalidation/erasure path remains required before illumination resumes.
    pub fn maintain<D: DisplayDevice>(&mut self, display: &mut D, shell: &Shell) {
        self.refresh_inner(display, shell, false);
    }
    fn refresh_inner<D: DisplayDevice>(&mut self, display: &mut D, shell: &Shell, draw: bool) {
        self.observe_forced_lock();
        display.service();
        self.state
            .set_native_brightness(display.native_brightness());
        let mode = self.state.graphics_mode();
        if self.graphics_mode != mode || self.energy_saver != self.state.energy_saver() {
            self.graphics_mode = mode;
            self.energy_saver = self.state.energy_saver();
            let quality = match mode {
                gen_system::graphics::Mode::Maximum => gen_graphics::pacing::Quality::High,
                gen_system::graphics::Mode::Balanced => gen_graphics::pacing::Quality::Medium,
                gen_system::graphics::Mode::Low => gen_graphics::pacing::Quality::Low,
            };
            self.quality = gen_graphics::pacing::AdaptiveQuality::limited(
                quality,
                self.state.presentation_hz(),
            );
            self.pacer.set_hz(self.quality.hz, timer::microseconds());
            // A profile change cannot grant an immediate second ordinary CPU
            // frame. The retained submission deadline needs no idle wake.
            self.scene.invalidate();
            self.prepared_scene = None;
            self.frame_stats = Default::default();
            self.stats_since = timer::microseconds();
            self.next_status = 0;
            let _ = writeln!(
                Console,
                "ENERGY_POLICY enabled={} normal_cpu_budget_us={} period_us={} presentation_hz={}",
                self.energy_saver,
                gen_system::energy::CPU_BUDGET_US,
                gen_system::energy::PERIOD_US,
                self.state.presentation_hz()
            );
        }
        self.benchmark_tick(shell);
        use gen_graphics::supervisor::State as GraphicsState;
        if display.display_failed() && self.graphics.state() != GraphicsState::Unavailable {
            self.graphics
                .fault(gen_graphics::GraphicsError::DeviceLost, false);
            self.state.clear_private_view(timer::milliseconds());
            self.state.lock_prompt(timer::milliseconds());
            self.request = Some(SystemRequest::Emergency);
            display.set_power(gen_hal::display::Power {
                on: false,
                brightness: 0,
            });
            let _ = writeln!(
                Console,
                "DISPLAY_FAILED: session locked / buffers quarantined"
            );
        }
        if self.graphics.state() == GraphicsState::Recovering {
            self.graphics.recover(display.recover_graphics());
            if self.graphics.state() == GraphicsState::Cpu {
                self.gpu_ready = false;
                self.backend_name = "cpu-recovery";
                self.pending_frames = [None; 2];
                self.pixels.fill(0);
                self.scene.invalidate();
                self.prepared_scene = None;
                self.state.invalidate();
                self.frame_stats = Default::default();
                self.stats_since = timer::microseconds();
                let _ = writeln!(Console, "GRAPHICS_RECOVERED: CPU / locked / DMA stopped");
            } else {
                if self.graphics.state() == GraphicsState::Recovering {
                    timer::schedule_frame(Some(timer::microseconds().saturating_add(1000)));
                }
                return;
            }
        }
        if self.graphics.state() == GraphicsState::Unavailable {
            return;
        }
        let mut defer_cpu = false;
        if !draw {
            let covered = self.state.screen_off()
                || !self.projection_ready()
                || self.visible_security_revision != Self::security_key(shell);
            if covered && display.native_brightness() {
                display.set_power(gen_hal::display::Power {
                    on: false,
                    brightness: 0,
                });
            }
            // A platform without a physical cover must draw a restrictive
            // transition immediately. Ordinary frames still wait for the
            // device owner, keeping allocations/drawing out of its deadline.
            if !covered || display.native_brightness() {
                defer_cpu = true;
            }
        }
        if let Some(gpu) = display.graphics() {
            self.graphics.activated(true);
            let result = if core::mem::take(&mut self.inject_gpu_fault) {
                Err(gen_graphics::GraphicsError::DeviceLost)
            } else {
                self.refresh_gpu::<D>(gpu, shell, draw)
            };
            if let Err(error) = result {
                let recovery = gpu.begin_recovery();
                self.graphics.fault(
                    error,
                    recovery != gen_graphics::supervisor::Recovery::Unavailable,
                );
                self.commands.fill(gen_graphics::Command::EMPTY);
                self.prepared_scene = None;
                self.state.clear_private_view(timer::milliseconds());
                self.state.lock_prompt(timer::milliseconds());
                self.request = Some(SystemRequest::Emergency);
                self.pending_frames = [None; 2];
                let _ = writeln!(
                    Console,
                    "GRAPHICS_FAILED: {error:?} / recovery={recovery:?} / session lock requested"
                );
                timer::schedule_frame(Some(timer::microseconds().saturating_add(1000)));
            }
            // Illumination is allowed only after the covered frame has retired
            // through the presenter's ordered scanout contract. Sleep can turn
            // it off immediately, even with rendering in flight.
            display.set_power(gen_hal::display::Power {
                on: !self.state.screen_off()
                    && result.is_ok()
                    && self.projection_ready()
                    && self.gpu_visible_epoch == Some(self.epoch)
                    // A service restriction can arrive during preparation.
                    // It wins over an older accepted frame before lighting.
                    && self.visible_security_revision == Self::security_key(shell),
                brightness: self.state.desktop().brightness(),
            });
            if !self.projection_ready()
                || self.visible_security_revision != Self::security_key(shell)
            {
                display.set_power(gen_hal::display::Power {
                    on: false,
                    brightness: 0,
                });
            }
            return;
        }
        if self
            .cpu_submission
            .is_some_and(|stamp| !self.security_current(stamp, shell))
        {
            self.reject_cpu_frame(display, shell);
            return;
        }
        if self.progress_cpu_cover(display, shell) {
            return;
        }
        let Some(stamp) = self.capture_security(shell) else {
            self.reject_cpu_frame(display, shell);
            return;
        };
        if defer_cpu {
            timer::schedule_frame(None);
            return;
        }
        self.graphics.activated(false);
        self.presentation_pending = !display.cpu_available();
        if self.presentation_pending {
            timer::schedule_frame(Some(timer::microseconds().saturating_add(1000)));
            return;
        }
        if let Some(submitted) = self.cpu_submission.take() {
            self.visible_security_revision = submitted.revision;
        }
        let now = timer::milliseconds();
        let ceiling = D::CPU_MOTION_HZ.min(self.state.presentation_hz());
        self.cpu_hz = self.cpu_motion_rate.hz(ceiling);
        timer::set_motion_hz(self.cpu_hz);
        self.refresh_status(now);
        if self.state.energy_saver()
            && self.visible_security_revision == stamp.revision
            && timer::microseconds() < self.cpu_next_frame_us
            && self.state.needs_frame(now)
        {
            timer::schedule_frame(Some(self.cpu_next_frame_us));
            return;
        }
        let moving = self.state.animating(now) || self.state.interacting();
        let pace_motion = D::CPU_MOTION_HZ > 60 && moving && !self.state.energy_saver();
        timer::set_ui_active(moving);
        let explicit = self
            .state
            .presentation_deadline()
            .map(|t| t.saturating_mul(1000));
        if !pace_motion {
            self.cpu_motion_due = None;
        } else if let Some(due) = self.cpu_motion_due {
            let at = explicit.unwrap_or(u64::MAX).min(due);
            if self.visible_security_revision == stamp.revision && timer::microseconds() < at {
                timer::schedule_frame(Some(at));
                return;
            }
        }
        self.state.prepare_vectors(now);
        for id in gen_graphics::ImageId::PRESENTATION_BASE
            ..gen_graphics::ImageId::PRESENTATION_BASE + gen_graphics::ImageId::PRESENTATION_COUNT
        {
            self.state
                .publish_presentation_vector(gen_graphics::ImageId(id), now);
        }
        self.state.publish_vectors(now);
        timer::schedule_frame(
            self.state
                .presentation_deadline()
                .map(|t| t.saturating_mul(1000)),
        );
        let interval = if pace_motion {
            1
        } else {
            1_000 / u64::from(self.cpu_hz)
        };
        if !self.state.needs_frame_at_interval(now, interval) {
            return;
        }
        let start = timer::ticks();
        let kernel = crate::arch::cpu::scaler::Kernel::detect();
        let Some(damage) =
            self.renderer
                .render_scanout(self.pixels, &mut self.state, shell, now, &kernel)
        else {
            return;
        };
        if !self.security_current(stamp, shell) {
            self.reject_cpu_frame(display, shell);
            return;
        }
        let rendered = timer::microseconds();
        self.frame_stats
            .prepare
            .record(rendered - timer::ticks_to_microseconds(start));
        let regions = match &damage {
            gen_ui::FrameDamage::Full => None,
            gen_ui::FrameDamage::Region(r) => Some(core::slice::from_ref(r)),
            gen_ui::FrameDamage::Regions(set) => (!set.is_full()).then(|| set.regions()),
        };
        let covered = self.state.session_covered();
        let power = gen_hal::display::Power {
            on: !self.state.screen_off(),
            brightness: self.state.desktop().brightness(),
        };
        // A new security epoch and a cover always reconstruct the entire surface.
        let regions = regions.filter(|_| {
            !covered
                && self.cpu_cover_done.is_none()
                && self.visible_security_revision == stamp.revision
        });
        if regions.is_some_and(<[_]>::is_empty) {
            if pace_motion {
                self.schedule_cpu_motion(timer::ticks_to_microseconds(start), rendered, ceiling);
            }
            self.cpu_next_frame_us = rendered.saturating_add(1_000_000u64.div_ceil(30));
            display.set_power(power);
            if !self.security_current(stamp, shell) {
                self.reject_cpu_frame(display, shell);
            }
            return;
        }
        self.cpu_cover_done = None;
        let mut native = [gen_hal::PixelRect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        }; gen_ui::DamageSet::CAPACITY];
        let mut native_count = 0;
        let mut full_present = regions.is_none();
        if let Some(regions) = regions {
            for r in regions {
                let area = gen_hal::PixelRect {
                    x: r.x as usize,
                    y: r.y as usize,
                    width: r.w as usize,
                    height: r.h as usize,
                };
                match display
                    .compose(
                        self.pixels,
                        gen_ui::WIDTH,
                        gen_ui::HEIGHT,
                        Some(area),
                        &kernel,
                    )
                    .expect("validated regional UI composition")
                {
                    Some(area) => {
                        native[native_count] = area;
                        native_count += 1;
                    }
                    None => full_present = true,
                }
            }
        } else {
            display
                .compose(self.pixels, gen_ui::WIDTH, gen_ui::HEIGHT, None, &kernel)
                .expect("validated UI composition");
        }
        if !self.security_current(stamp, shell) {
            self.reject_cpu_frame(display, shell);
            return;
        }
        self.frame_stats
            .transfer
            .record(timer::microseconds() - rendered);
        let before_present = timer::microseconds();
        self.cpu_submission = Some(stamp);
        if covered {
            display.present_cover(self.state.screen_off());
        } else if full_present {
            display.present();
        } else {
            display.present_regions(&native[..native_count]);
        }
        if !self.security_current(stamp, shell) {
            self.reject_cpu_frame(display, shell);
            return;
        }
        let presented = timer::microseconds();
        self.cpu_motion_rate
            .record(presented.saturating_sub(timer::ticks_to_microseconds(start)));
        if pace_motion {
            self.schedule_cpu_motion(timer::ticks_to_microseconds(start), presented, ceiling);
        }
        self.cpu_next_frame_us = presented.saturating_add(1_000_000u64.div_ceil(30));
        self.presentation_pending = !display.cpu_available();
        if !self.presentation_pending {
            self.visible_security_revision = stamp.revision;
        }
        display.set_power(power);
        if !self.security_current(stamp, shell) {
            self.reject_cpu_frame(display, shell);
            return;
        }
        crate::platform::Active::record_cpu_frame(gen_hal::status::FrameTiming {
            render_us: rendered.saturating_sub(timer::ticks_to_microseconds(start)),
            scale_us: before_present.saturating_sub(rendered),
            present_us: presented.saturating_sub(before_present),
        });
        self.frame_stats
            .submit
            .record(timer::microseconds() - before_present);
        let us = (timer::ticks() - start) * 1_000_000 / timer::frequency().max(1);
        self.render_total_us = self.render_total_us.saturating_add(us);
        self.render_max_us = self.render_max_us.max(us);
    }
    fn schedule_cpu_motion(&mut self, start: u64, finish: u64, ceiling: u32) {
        let due = self.cpu_motion_rate.next_frame_us(start, finish, ceiling);
        self.cpu_motion_due = Some(due);
        let explicit = self
            .state
            .presentation_deadline()
            .map(|t| t.saturating_mul(1000));
        timer::schedule_frame(Some(explicit.unwrap_or(u64::MAX).min(due)));
    }
    pub fn changed(&mut self, shell: &Shell, toast: bool) {
        self.state.system_changed();
        if toast {
            self.state
                .notify(gen_ui::feedback(shell.last()), timer::milliseconds());
        }
    }
    pub fn terminal_private(&self) -> bool {
        self.state.terminal_private()
    }
    pub fn command(&mut self, line: &str) -> bool {
        if self.terminal_private() && line.trim_start().starts_with("ui ") {
            return true;
        }
        if line.trim() == "ui power-menu" {
            if let Some(effect) = self.state.open_power_menu(timer::milliseconds()) {
                self.request = Some(match effect {
                    Effect::Lock(true) => SystemRequest::Lock(true),
                    _ => return true,
                });
            }
            let _ = writeln!(Console, "POWER_MENU: {:?}", self.state.power_stage());
            return true;
        }
        if line.trim() == "ui power-status" {
            let _ = writeln!(
                Console,
                "POWER_MENU: {:?} / {:?}",
                self.state.power_stage(),
                self.state.power_capabilities()
            );
            return true;
        }
        if line.trim() == "ui power" {
            if self
                .state
                .system_button(gen_hal::SystemButton::Power, timer::milliseconds())
                .is_some()
            {
                self.request = Some(SystemRequest::Lock(true));
            }
            let _ = writeln!(Console, "DEVICE_SCREEN: {:?}", self.state.device_screen());
            return true;
        }
        if line.trim() == "ui display" {
            self.display_report();
            return true;
        }
        if line.trim() == "ui desktop" {
            let _ = writeln!(
                Console,
                "DESKTOP shortcuts={:?} favorites={:?} widgets={} profile={:?} connected={} layout={:?} orbit_level={:?} orbit_items={:?} glass={} header_visible={} app_content={:?} radial_expanded={} search_active={} open_task_count={} screen={:?} modal={:?} device_screen={:?} graphics={:?} motion={} accessibility_motion={}",
                self.state.desktop().shortcuts(),
                self.state.desktop().favorites(),
                self.state
                    .desktop()
                    .widgets()
                    .items()
                    .iter()
                    .flatten()
                    .count(),
                self.state.desktop().account().profile(),
                self.state.desktop().account().connected(),
                self.state.desktop().widgets().items(),
                self.state.radial_level(),
                self.state.radial_items(),
                self.state.desktop().glass_refraction(),
                self.state.header_visible(),
                self.state
                    .application_visible()
                    .then(|| self.state.application_layout().content),
                self.state.radial_expanded(),
                self.state.search_active(),
                self.state.open_task_count(),
                self.state.screen(),
                self.state.modal(),
                self.state.device_screen(),
                self.state.graphics_mode(),
                self.state.reduced_motion(),
                self.state.prefers_reduced_motion()
            );
            if gen_ui::layout::desktop::ENABLED && !self.state.session_covered() {
                let now = timer::milliseconds();
                let r = gen_ui::layout::desktop::work();
                let apps = self.state.launcher_layout(now).content;
                let _ = writeln!(
                    Console,
                    "DESKTOP_APPLICATIONS progress={} x={} y={} w={} h={}",
                    self.state.desktop_apps_extent(now),
                    apps.x,
                    apps.y,
                    apps.w,
                    apps.h
                );
                let _ = writeln!(
                    Console,
                    "DESKTOP_WORK x={} y={} w={} h={}",
                    r.x, r.y, r.w, r.h
                );
                let r = self.state.desktop_keyboard_button(now);
                let _ = writeln!(
                    Console,
                    "DESKTOP_KEYBOARD x={} y={} w={} h={} focused={} visible={}",
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    self.state.keyboard().focused(),
                    self.state.keyboard().visible()
                );
                for (action, r) in self.state.desktop_dock() {
                    let _ = writeln!(
                        Console,
                        "DOCK_TARGET action={:?} x={} y={} w={} h={}",
                        action, r.x, r.y, r.w, r.h
                    );
                }
                let r = self.state.launcher_layout(now).search;
                let _ = writeln!(
                    Console,
                    "DESKTOP_SEARCH x={} y={} w={} h={} progress={} active={} context={:?}",
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    if self.state.search_visible() {
                        self.state.search_progress(now)
                    } else {
                        0
                    },
                    self.state.search_active(),
                    self.state.search_context()
                );
                let r = self.state.header_layout().logo.inset(-6);
                let _ = writeln!(
                    Console,
                    "DESKTOP_OVERVIEW x={} y={} w={} h={} progress={}",
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    if self.state.modal() == Some(gen_ui::Modal::Controls) {
                        self.state.progress(now)
                    } else {
                        0
                    }
                );
                if self
                    .state
                    .desktop_window(gen_app_contract::AppId::Settings)
                    .is_some()
                {
                    let l = gen_ui::layout::settings::desktop(&self.state);
                    for (i, (screen, _, _)) in gen_ui::layout::settings::SECTIONS.iter().enumerate()
                    {
                        let r = l.section(i);
                        let _ = writeln!(
                            Console,
                            "SETTINGS_NAV screen={:?} x={} y={} w={} h={}",
                            screen, r.x, r.y, r.w, r.h
                        );
                    }
                }
            }
            for (index, placement) in self
                .state
                .open_task_placements(timer::milliseconds())
                .enumerate()
            {
                let r = placement.target;
                let _ = writeln!(
                    Console,
                    "OPEN_TASK index={} app={:?} x={} y={} w={} h={}",
                    index, placement.app, r.x, r.y, r.w, r.h
                );
            }
            // Read-only diagnostic geometry from the very same projections as
            // drawing and input. Smoke tests must not duplicate layout math.
            let now = timer::milliseconds();
            let setup = self.state.account_setup_state();
            let _ = writeln!(
                Console,
                "CLOUD_ACCOUNT active={} setup={} page={} busy={}",
                self.state.cloud_account_active(),
                setup.is_some(),
                setup.map_or("none", |s| s.0),
                setup.is_some_and(|s| s.1)
            );
            for (name, r) in self.state.account_setup_targets(now).into_iter().flatten() {
                let _ = writeln!(
                    Console,
                    "UI_RECT name={} x={} y={} w={} h={}",
                    name, r.x, r.y, r.w, r.h
                );
            }
            if self.state.screen().settings_page()
                == Some(gen_ui::settings::SettingsPage::KeyPortfolio)
                && !self.state.session_covered()
            {
                use gen_app_contract::key_portfolio::{Algorithm, Page};
                use gen_ui::KeyPortfolioControl as C;
                let p = self.state.key_portfolio_projection();
                let keys = match &p.page {
                    Page::Keys(page) => page.items.as_slice(),
                    Page::Versions(page) => page.items.as_slice(),
                    _ => &[],
                };
                let page_name = match &p.page {
                    Page::Keys(_) => "keys",
                    Page::Devices(_) => "devices",
                    Page::Receivers(_) => "receivers",
                    Page::History(_) => "history",
                    Page::Versions(_) => "versions",
                    Page::Recovery(_) => "recovery",
                    Page::Enrollment(_) => "enrollment",
                };
                let pending = self.state.key_portfolio_pending();
                let _ = writeln!(
                    Console,
                    "KEY_PORTFOLIO_STATE available={} pending={} keys={} revision={} error={} generation={} page={}",
                    p.available,
                    pending.is_some(),
                    keys.iter().flatten().count(),
                    p.revision,
                    p.error.is_some(),
                    pending.map_or(0, |r| r.generation),
                    page_name
                );
                for (index, key) in keys.iter().flatten().enumerate() {
                    let _ = writeln!(
                        Console,
                        "KEY_PORTFOLIO_KEY index={} version={} state={:?} algorithm={:?} local={:?} fingerprint={} recipients={}",
                        index,
                        key.version,
                        key.state,
                        key.algorithm,
                        key.local,
                        PublicFingerprint(&key.fingerprint),
                        key.recipients
                    );
                    if let Some(r) = self.state.key_portfolio_target(C::Open(key.id), now) {
                        let _ = writeln!(
                            Console,
                            "KEY_PORTFOLIO_TARGET action=open{} x={} y={} w={} h={}",
                            index, r.x, r.y, r.w, r.h
                        );
                    }
                    if let Some(r) = self.state.key_portfolio_target(C::Versions(key.id), now) {
                        let _ = writeln!(
                            Console,
                            "KEY_PORTFOLIO_TARGET action=versions{} x={} y={} w={} h={}",
                            index, r.x, r.y, r.w, r.h
                        );
                    }
                }
                let devices = match &p.page {
                    Page::Devices(page) => page.items.as_slice(),
                    Page::Receivers(page) => page.devices.items.as_slice(),
                    _ => &[],
                };
                for (index, device) in devices.iter().flatten().enumerate() {
                    let _ = write!(
                        Console,
                        "KEY_PORTFOLIO_DEVICE index={} current={} active={} epoch={} fingerprint={} receiving=",
                        index,
                        device.current,
                        device.active,
                        device.epoch,
                        PublicFingerprint(&device.id)
                    );
                    if let Some(receiving) = &device.receiving_fingerprint {
                        let _ = writeln!(Console, "{}", PublicFingerprint(receiving));
                    } else {
                        let _ = writeln!(Console, "none");
                    }
                    let (name, control) = if matches!(&p.page, Page::Receivers(_)) {
                        ("receiver", C::OpenReceiver(device.id))
                    } else {
                        ("device", C::OpenDevice(device.id))
                    };
                    if let Some(r) = self.state.key_portfolio_target(control, now) {
                        let _ = writeln!(
                            Console,
                            "KEY_PORTFOLIO_TARGET action={}{} x={} y={} w={} h={}",
                            name, index, r.x, r.y, r.w, r.h
                        );
                    }
                }
                if let Page::Enrollment(enrollment) = &p.page {
                    let _ = writeln!(
                        Console,
                        "KEY_PORTFOLIO_ENROLLMENT state={:?} code={} device={} receiving={} expires={}",
                        enrollment.state,
                        enrollment.code.as_str(),
                        PublicFingerprint(&enrollment.device),
                        PublicFingerprint(&enrollment.receiving_fingerprint),
                        enrollment.expires_at
                    );
                }
                for (action, control) in [
                    ("refresh", C::Refresh),
                    ("reload", C::Reload),
                    ("next", C::Next),
                    ("create-encryption", C::Create(Algorithm::MlKem768)),
                    ("create-signing", C::Create(Algorithm::MlDsa65)),
                    ("create-symmetric", C::Create(Algorithm::XgenK512)),
                    ("rotate", C::Rotate),
                    ("revoke", C::Revoke),
                    ("confirm", C::Confirm),
                    ("back", C::Back),
                    ("connect", C::Connect),
                    ("devices", C::Devices),
                    ("next-devices", C::NextDevices),
                    ("add-device", C::AddDevice),
                    ("review-device", C::ReviewDevice),
                    ("focus0", C::Focus(0)),
                    ("focus1", C::Focus(1)),
                    ("submit-enrollment", C::SubmitEnrollment),
                    ("poll-enrollment", C::PollEnrollment),
                    ("approve-enrollment", C::ApproveEnrollment),
                    ("receivers", C::Receivers),
                    ("next-receivers", C::NextReceivers),
                    ("share-key", C::ShareKey),
                    ("import-key", C::ImportKey),
                    ("history", C::History),
                    ("next-history", C::NextHistory),
                    ("next-versions", C::NextVersions),
                    ("recovery", C::Recovery),
                    ("recovery-help", C::RecoveryHelp),
                    ("revoke-recovery", C::RevokeRecovery),
                    ("activate-recovery", C::ActivateRecovery),
                    ("abandon-recovery", C::AbandonRecovery),
                ] {
                    if let Some(r) = self.state.key_portfolio_target(control, now) {
                        let _ = writeln!(
                            Console,
                            "KEY_PORTFOLIO_TARGET action={} x={} y={} w={} h={}",
                            action, r.x, r.y, r.w, r.h
                        );
                    }
                }
            }
            let launcher = self.state.launcher_layout(now);
            let search = self.state.search_layout(now);
            for (name, r) in [
                ("launcher_rail", launcher.rail),
                ("launcher_content", launcher.content),
                ("launcher_clock", launcher.clock),
                (
                    "search_button",
                    self.state
                        .group_search_bounds(now)
                        .unwrap_or(launcher.search),
                ),
                ("search_field", search.field),
                ("search_results", search.results),
                ("search_close", search.close),
                ("communication", launcher.communication),
                ("notifications_button", self.state.notifications_button(now)),
                ("communication_body", launcher.communication_body()),
                ("communication_gesture", launcher.communication_gesture),
                ("communication_close", launcher.communication_close),
                ("communication_contacts", launcher.communication_tab(0)),
                ("communication_messages", launcher.communication_tab(1)),
                ("communication_calls", launcher.communication_tab(2)),
                ("communication_action", launcher.communication_action()),
                ("communication_dial", launcher.communication_call_tab(0)),
                ("communication_history", launcher.communication_call_tab(1)),
                (
                    "communication_voicemail",
                    launcher.communication_call_tab(2),
                ),
                (
                    "communication_all_calls",
                    launcher.communication_history_filter(0),
                ),
                (
                    "communication_missed_calls",
                    launcher.communication_history_filter(1),
                ),
                ("apps_viewport", launcher.apps_viewport()),
                ("widgets_viewport", launcher.widgets_viewport()),
                ("library_back", launcher.library_back()),
                (
                    "library_expand",
                    gen_ui::library_layout::expand(launcher, self.state.editing()),
                ),
                ("library_done", launcher.library_back()),
                ("orbit_name", gen_ui::layout::orbit::name(&self.state)),
                ("orbit_save", gen_ui::layout::orbit::save(&self.state)),
                (
                    "open_tasks_viewport",
                    self.state.open_task_layout(now).viewport,
                ),
            ] {
                let _ = writeln!(
                    Console,
                    "UI_RECT name={} x={} y={} w={} h={}",
                    name, r.x, r.y, r.w, r.h
                );
            }
            if self.state.screen() == Screen::Home && self.state.open_task_count() > 0 {
                let r = self.state.launcher_layout(now).communication;
                let _ = writeln!(
                    Console,
                    "UI_RECT name=open_tasks_drop x={} y={} w={} h={}",
                    r.x, r.y, r.w, r.h
                );
            }
            if self.state.search_active() {
                let count = self.state.local_search_count();
                for index in 0..count.min(64) {
                    let r = search.result(index, count);
                    let _ = writeln!(
                        Console,
                        "UI_RECT name=search_result{} x={} y={} w={} h={}",
                        index, r.x, r.y, r.w, r.h
                    );
                }
            }
            if let Some(r) = self.state.library_add(now) {
                let _ = writeln!(
                    Console,
                    "UI_RECT name=library_add x={} y={} w={} h={}",
                    r.x, r.y, r.w, r.h
                );
            }
            for (name, rect) in [
                ("widget_add", self.state.widget_add_rect(now)),
                ("widget_done", self.state.widget_done_rect(now)),
            ] {
                if let Some(r) = rect {
                    let _ = writeln!(
                        Console,
                        "UI_RECT name={} x={} y={} w={} h={}",
                        name, r.x, r.y, r.w, r.h
                    );
                }
            }
            if let Some(gen_ui::Modal::WidgetEditor(Some(index))) = self.state.modal()
                && let Some(widget) = self.state.desktop().widgets().items()[index]
            {
                let _ = writeln!(
                    Console,
                    "WIDGET_TAGS count={} editing={} focused={} input_bytes={}",
                    widget.tags.len(),
                    self.state.widget_tags_editing(),
                    self.state.keyboard().focused(),
                    self.state.query().as_str().len()
                );
                if self.state.widget_tags_editing() {
                    let l = gen_ui::layout::widget_editor::TagsLayout::new(self.state.handedness());
                    for (name, r) in [
                        ("widget_tag_input", l.input),
                        ("widget_tag_add", l.add),
                        ("widget_tag_back", l.back),
                    ] {
                        let _ = writeln!(
                            Console,
                            "UI_RECT name={} x={} y={} w={} h={}",
                            name, r.x, r.y, r.w, r.h
                        );
                    }
                    for i in 0..gen_desktop::widgets::tags::COMPLETIONS {
                        if self
                            .state
                            .widget_tag_choice(i, gen_ui::search_layout::TagScope::Editor)
                            .is_some()
                        {
                            let r = l.suggestion(i, self.state.handedness());
                            let _ = writeln!(
                                Console,
                                "UI_RECT name=widget_tag_suggestion{} x={} y={} w={} h={}",
                                i, r.x, r.y, r.w, r.h
                            );
                        }
                    }
                } else {
                    let r = gen_ui::layout::widget_editor::EditorLayout::new(
                        gen_ui::HEIGHT as i32,
                        widget.span,
                    )
                    .tags(widget.stack != 0);
                    let _ = writeln!(
                        Console,
                        "UI_RECT name=widget_tags x={} y={} w={} h={}",
                        r.x, r.y, r.w, r.h
                    );
                }
            }
            if self.state.search_active()
                && self.state.search_context() == gen_desktop::search::SearchContext::Widgets
            {
                for i in 0..gen_desktop::widgets::tags::COMPLETIONS {
                    if self
                        .state
                        .widget_tag_choice(i, gen_ui::search_layout::TagScope::Search)
                        .is_some()
                    {
                        let r = self.state.search_layout(now).tag_completion(i);
                        let _ = writeln!(
                            Console,
                            "UI_RECT name=tag_completion{} x={} y={} w={} h={}",
                            i, r.x, r.y, r.w, r.h
                        );
                    }
                }
            }
            for slot in 0..gen_desktop::widgets::CAPACITY {
                if let Some(r) = self.state.widget_rect(slot, now) {
                    let _ = writeln!(
                        Console,
                        "WIDGET_RECT slot={} x={} y={} w={} h={}",
                        slot, r.x, r.y, r.w, r.h
                    );
                    if self.state.editing() {
                        let r = gen_ui::layout::widgets::remove(r, self.state.handedness());
                        let _ = writeln!(
                            Console,
                            "UI_RECT name=widget_remove{} x={} y={} w={} h={}",
                            slot, r.x, r.y, r.w, r.h
                        );
                    }
                }
            }
            for index in 0..gen_desktop::orbit::MAX_ENTRIES {
                if let Some(p) = self.state.library_placement(index, now) {
                    let r = p.target;
                    let icon = p.icon;
                    let _ = writeln!(
                        Console,
                        "LIBRARY_RECT index={} item={:?} x={} y={} w={} h={} ix={} iy={} iw={} ih={} category={:?} catalogue={}",
                        index,
                        p.item,
                        r.x,
                        r.y,
                        r.w,
                        r.h,
                        icon.x,
                        icon.y,
                        icon.w,
                        icon.h,
                        p.category,
                        p.catalogue
                    );
                }
            }
            if let Some(group) = self.state.radial_level() {
                for item in self
                    .state
                    .desktop()
                    .orbit()
                    .children(Some(group))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    if let Some(r) = self.state.group_item_bounds(*item, now) {
                        let _ = writeln!(
                            Console,
                            "GROUP_RECT item={:?} x={} y={} w={} h={}",
                            item, r.x, r.y, r.w, r.h
                        );
                    }
                }
            }
            let controls = self.state.controls_layout(now);
            if self.state.screen().is_settings() && self.state.modal().is_none() {
                let r = self.state.settings_viewport(now);
                let _ = writeln!(
                    Console,
                    "UI_RECT name=settings_viewport x={} y={} w={} h={}",
                    r.x, r.y, r.w, r.h
                );
                for (key, r) in self.state.settings_entries(now) {
                    let _ = writeln!(
                        Console,
                        "UI_RECT name=settings_{} x={} y={} w={} h={}",
                        key, r.x, r.y, r.w, r.h
                    );
                }
            }
            for (name, r) in [
                ("controls_logo", controls.logo),
                ("controls_clock", controls.clock),
                ("controls_date", controls.date),
                ("controls_battery", controls.battery),
                ("controls_favorites", controls.favorites),
                ("controls_grid", controls.grid_viewport),
                ("controls_brightness", controls.brightness),
                ("settings_search", gen_ui::layout::settings::SEARCH),
                ("preferences_close", gen_ui::layout::appearance::CLOSE),
                ("preferences_motion", gen_ui::layout::appearance::MOTION),
                ("preferences_contrast", gen_ui::layout::appearance::CONTRAST),
                ("preferences_refraction", gen_ui::layout::appearance::SLIDER),
                (
                    "refraction_track",
                    self.state
                        .settings_slider(gen_ui::settings::Slider::Refraction, now)
                        .map_or(gen_ui::layout::appearance::TRACK, |s| s.track),
                ),
                ("refraction_preset0", gen_ui::layout::appearance::preset(0)),
                ("refraction_preset1", gen_ui::layout::appearance::preset(1)),
                ("refraction_preset2", gen_ui::layout::appearance::preset(2)),
                (
                    "handedness_right",
                    gen_ui::layout::appearance::handedness_choice(0),
                ),
                (
                    "handedness_left",
                    gen_ui::layout::appearance::handedness_choice(1),
                ),
            ] {
                let _ = writeln!(
                    Console,
                    "UI_RECT name={} x={} y={} w={} h={}",
                    name, r.x, r.y, r.w, r.h
                );
            }
            for index in controls.visible_slots() {
                let r = controls.pool(index);
                let _ = writeln!(
                    Console,
                    "UI_RECT name=controls_grid_cell{} x={} y={} w={} h={}",
                    index, r.x, r.y, r.w, r.h
                );
            }
            for control in Control::ALL {
                let r = self.state.control_rect(control, now);
                let _ = writeln!(
                    Console,
                    "CONTROL_RECT control={:?} x={} y={} w={} h={}",
                    control, r.x, r.y, r.w, r.h
                );
            }
            for (node, r) in self.state.application_targets(now) {
                let _ = writeln!(
                    Console,
                    "NODE_RECT id={} x={} y={} w={} h={}",
                    node, r.x, r.y, r.w, r.h
                );
            }
            for (node, kind, r) in self.state.application_geometry(now) {
                let _ = writeln!(
                    Console,
                    "SCENE_RECT id={} kind={:?} x={} y={} w={} h={}",
                    node, kind, r.x, r.y, r.w, r.h
                );
            }
            // Read-only probe of the same input gate used by pointer/keyboard.
            // Authentication completion and an interactive presentation are
            // distinct; fixtures must await the latter without fixed sleeps.
            let _ = writeln!(
                Console,
                "UI_PRESENTATION interactive={}",
                self.projection_ready() && !self.state.lock_handoff_active(now)
            );
            for (action, r) in self.state.orbit_targets() {
                let _ = writeln!(
                    Console,
                    "ORBIT_RECT action={:?} x={} y={} w={} h={}",
                    action, r.x, r.y, r.w, r.h
                );
            }
            if let Some(menu) = self.state.app_menu_layout() {
                for index in 0..menu.count {
                    if let (Some(action), Some(r)) =
                        (self.state.app_menu_action(index), menu.row(index))
                    {
                        let _ = writeln!(
                            Console,
                            "MENU_RECT action={:?} x={} y={} w={} h={}",
                            action, r.x, r.y, r.w, r.h
                        );
                    }
                }
            }
            let _ = writeln!(Console, "UI_EDIT active={}", self.state.editing());
            for window in self.state.desktop_windows() {
                let b = window.bounds;
                let _ = writeln!(
                    Console,
                    "WINDOW_RECT app={:?} x={} y={} w={} h={} minimized={} maximized={} interactive={}",
                    window.app,
                    b.x,
                    b.y,
                    b.width,
                    b.height,
                    window.minimized,
                    window.maximized(),
                    self.state.desktop_window_interactive(window.app, now)
                );
                for (name, r) in [
                    ("move", self.state.desktop_window_title_target(window)),
                    ("resize", self.state.desktop_window_resize_target(window)),
                    ("minimize", self.state.desktop_window_controls(window)[0]),
                    ("maximize", self.state.desktop_window_controls(window)[1]),
                    ("close", self.state.desktop_window_controls(window)[2]),
                ] {
                    let _ = writeln!(
                        Console,
                        "WINDOW_TARGET app={:?} action={} x={} y={} w={} h={}",
                        window.app, name, r.x, r.y, r.w, r.h
                    );
                }
            }
            let _ = writeln!(
                Console,
                "ENERGY_STATE enabled={} preferred={:?} effective={:?} presentation_hz={}",
                self.state.energy_saver(),
                self.state.preferred_graphics_mode(),
                self.state.graphics_mode(),
                self.state.presentation_hz()
            );
            let private = (0..self.state.notification_count())
                .filter(|&index| {
                    self.state
                        .notification(index)
                        .is_some_and(|entry| entry.private)
                })
                .count();
            let _ = writeln!(
                Console,
                "UI_NOTIFICATIONS count={} private_count={} covered={}",
                self.state.notification_count(),
                private,
                self.state.session_covered()
            );
            let now = timer::milliseconds();
            for action in ["preferences", "push", "focus", "back"] {
                if let Some(r) = self.state.notification_preferences_target(action, now) {
                    let _ = writeln!(
                        Console,
                        "UI_RECT name=notification_{} x={} y={} w={} h={}",
                        action, r.x, r.y, r.w, r.h
                    );
                }
            }
            let _ = writeln!(
                Console,
                "UI_PUSH_PENDING count={}",
                self.state.push_pending_count()
            );
            let _ = writeln!(
                Console,
                "UI_WORKSPACE handedness={:?} communication_route={:?} window_mode={:?}",
                self.state.handedness(),
                self.state.communication_route(),
                self.state.window_mode()
            );
            let visual = self.state.desktop().appearance();
            let _ = writeln!(
                Console,
                "UI_APPEARANCE transparency={} border={} tint={:?} palette={:x?} concentration={} wallpaper_builds={} offset={:?} saved={}",
                visual.glass.transparency(),
                visual.glass.border(),
                visual.glass.tint().map(|c| c.value()),
                gen_desktop::appearance::ColorTarget::WALLPAPER
                    .map(|c| visual.wallpaper.color(c).value()),
                visual.glass.concentration(),
                self.renderer.stats().wallpaper_builds,
                self.state.wallpaper_offset(timer::milliseconds()),
                self.preferences_saved == Some(self.state.preferences_revision())
            );
            for kind in gen_ui::settings::Slider::ALL {
                if let Some(slider) = self.state.settings_slider(kind, timer::milliseconds()) {
                    let r = slider.track;
                    let _ = writeln!(
                        Console,
                        "UI_RECT name=slider_{} x={} y={} w={} h={}",
                        kind.key(),
                        r.x,
                        r.y,
                        r.w,
                        r.h
                    );
                }
            }
            return true;
        }
        if line.trim() == "ui bench" {
            if self.state.session_covered() {
                return true;
            }
            let now = timer::milliseconds();
            self.state.navigate(Screen::Home, now);
            self.benchmark = Some((now, 0));
            let _ = writeln!(Console, "GRAPHICS_BENCH_STARTED duration_ms=10000");
            return true;
        }
        if line.trim() == "ui stats-reset" {
            self.state.reset_application_stats();
            self.scene.application_builds = 0;
            self.scene.application_reuses = 0;
            self.frame_stats = Default::default();
            timer::reset_wake_stats();
            self.stats_since = timer::microseconds();
            self.pacer.missed = 0;
            self.pending_frames = [None; 2];
            let _ = writeln!(Console, "GRAPHICS_STATS_RESET");
            return true;
        }
        if line.trim() == "ui gpu-fault" {
            if self.graphics.state() == gen_graphics::supervisor::State::Active {
                // Next refresh follows the real stop/recovery path; no driver or
                // untrusted command is submitted by this diagnostic.
                self.inject_gpu_fault = true;
                self.state.invalidate();
                let _ = writeln!(Console, "GPU_FAULT_INJECTED");
            }
            return true;
        }
        if line.trim() == "ui assistant" {
            let state = self.state.assistant_snapshot();
            let _ = writeln!(
                Console,
                "ASSISTANT_STATE availability={:?} phase={:?} enabled={} voice_preference={} providers={} persisted={} pending={} home={} error={:?}",
                state.projection.availability,
                state.projection.phase,
                state.preferences.enabled,
                state.preferences.voice,
                state.providers,
                state.persisted,
                self.state.assistant_pending(),
                self.state.assistant_on_home(),
                state.error
            );
            let native = self.state.assistant_intent_projection();
            let _ = writeln!(
                Console,
                "ASSISTANT_NATIVE available={} visible={} pending={} phase={:?} tasks={} completed={} generations={} tools={} review={} review_complete={}",
                self.state.assistant_intent_available(),
                self.state.assistant_intent_visible(),
                self.state.assistant_intent_pending(),
                native.map(|p| p.phase),
                native.map_or(0, |p| p.task_count),
                native.map_or(0, |p| p.completed),
                native.map_or(0, |p| p.generations),
                native.map_or(0, |p| p.tools),
                native.is_some_and(|p| p.review.is_some()),
                native
                    .and_then(|p| p.review.as_ref())
                    .is_some_and(|r| r.complete)
            );
            for (name, control) in [
                ("input", gen_ui::AssistantIntentControl::Focus),
                ("submit", gen_ui::AssistantIntentControl::Submit),
                ("cancel", gen_ui::AssistantIntentControl::Cancel),
                ("confirm", gen_ui::AssistantIntentControl::Confirm(true)),
                ("refuse", gen_ui::AssistantIntentControl::Confirm(false)),
            ] {
                if let Some(rect) = self
                    .state
                    .assistant_intent_target(control, timer::milliseconds())
                {
                    let _ = writeln!(
                        Console,
                        "ASSISTANT_RECT name={} x={} y={} w={} h={}",
                        name, rect.x, rect.y, rect.w, rect.h
                    );
                }
            }
            return true;
        }
        if line.trim() == "ui stats" {
            let network_irq = crate::platform::Active::network_interrupt_count();
            let _ = writeln!(
                Console,
                "NETWORK_IRQ supported={} count={}",
                network_irq.is_some(),
                network_irq.unwrap_or(0)
            );
            let energy = crate::scheduler::energy_statistics();
            let _ = writeln!(
                Console,
                "ENERGY_STATS enabled={} ordinary_cpu_us={} deferred_overrun_us={} budget_percent=30 period_us=100000",
                self.state.energy_saver(),
                energy.map_or(0, |s| s.cpu_us),
                energy.map_or(0, |s| s.overrun_us)
            );
            let st = &self.frame_stats;
            let app = self.state.application_stats();
            let _ = writeln!(
                Console,
                "APPLICATION_WORK received={} identical={} local={} full={} text_builds={} text_reuses={} gpu_builds={} gpu_reuses={}",
                app.received,
                app.identical,
                app.local,
                app.full,
                app.text_builds,
                app.text_reuses,
                self.scene.application_builds,
                self.scene.application_reuses
            );
            let _ = writeln!(
                Console,
                "GRAPHICS_VISIBILITY generation={} visible={} pending={}",
                self.epoch,
                self.gpu_visible_epoch == Some(self.epoch),
                self.pending_frames.iter().flatten().count()
            );
            let _ = writeln!(
                Console,
                "GRAPHICS_STATS backend={} target_hz={} quality={:?} submitted={} completed={} prepare_mean_us={} prepare_p95_upper_us={} transfer_mean_us={} submit_mean_us={} completion_p95_upper_us={} input_p95_upper_us={} backpressure={} missed={} elapsed_us={} presented=unknown",
                self.backend_name,
                if self.gpu_ready {
                    self.pacer.hz()
                } else {
                    self.cpu_hz
                },
                self.quality.quality,
                st.submit.count,
                st.completion.count,
                st.prepare.mean(),
                st.prepare.percentile_upper(95),
                st.transfer.mean(),
                st.submit.mean(),
                st.completion.percentile_upper(95),
                st.input_to_submit.percentile_upper(95),
                st.backpressure,
                self.pacer.missed,
                timer::microseconds().saturating_sub(self.stats_since)
            );

            let _ = writeln!(
                Console,
                "GRAPHICS_TIMING encode_mean_us={} encode_p95_us={} transfer_p95_us={} queue_p95_us={} wake_late_p95_us={} wake_late_mean_us={} transport_requests={} transport_notifications={}",
                st.encode.mean(),
                st.encode.percentile_upper(95),
                st.transfer.percentile_upper(95),
                st.submit.percentile_upper(95),
                st.lateness.percentile_upper(95),
                st.lateness.mean(),
                st.transport_requests,
                st.transport_notifications
            );
            let _ = writeln!(
                Console,
                "SCHEDULER switches={} epoch={} application_surfaces_built={}",
                crate::scheduler::switches(),
                crate::service::epoch(),
                self.scene.application_builds
            );
            let _ = writeln!(
                Console,
                "GRAPHICS_WORK prepared={} overlapped={} discarded={} age_p95_us={} commands={} max_commands={} layer_clears={} blurs={} clipped_area={} prepare_total_us={} accounting_mean_us={}",
                st.prepare.count,
                st.overlapped_preparations,
                st.discarded_preparations,
                st.prepared_age.percentile_upper(95),
                st.commands,
                st.max_commands,
                st.layer_clears,
                st.blurs,
                st.clipped_area,
                st.prepare.total_us,
                st.accounting.mean()
            );
            for (name, timing) in [
                ("prepare", &st.prepare),
                ("encode", &st.encode),
                ("completion", &st.completion),
                ("input_submit", &st.input_to_submit),
            ] {
                let _ = writeln!(
                    Console,
                    "GRAPHICS_DISTRIBUTION stage={} count={} p50_upper_us={} p95_upper_us={} p99_upper_us={} max_us={}",
                    name,
                    timing.count,
                    timing.percentile_upper(50),
                    timing.percentile_upper(95),
                    timing.percentile_upper(99),
                    timing.max_us
                );
            }
            let (wakes, late, max) = timer::wake_stats();
            let _ = writeln!(
                Console,
                "TIMER_STATS frame_wakes={wakes} irq_late_mean_us={late} irq_late_max_us={max}"
            );
            let mut stats = self.renderer.stats();
            if self.gpu_ready {
                stats.frames = self.scene.frames;
                stats.backdrop_blurs = self.scene.blurs;
            }
            let _ = writeln!(
                Console,
                "UI_STATS frames={} blur={} mean_us={} max_us={} cache_bytes={} partial={}",
                stats.frames,
                stats.backdrop_blurs,
                self.render_total_us / stats.frames.max(1),
                self.render_max_us,
                gen_ui::CACHE_PIXELS * 4,
                stats.partial_frames
            );
            return true;
        }
        if line.trim() == "ui license" {
            let _ = write!(Console, "{}", gen_ui::typography::LICENSE);
            return true;
        }
        if self.state.command(line, timer::milliseconds()) {
            let _ = writeln!(
                Console,
                "UI: {:?} / {:?} / search={}",
                self.state.screen(),
                self.state.modal(),
                self.state.search_active()
            );
            true
        } else {
            false
        }
    }
    pub fn input(&mut self, sample: gen_hal::InputSample, shell: &Shell) -> Option<App> {
        if self.observe_forced_lock() || !self.projection_ready() {
            return None;
        }
        let event = sample.event;
        if matches!(
            self.graphics.state(),
            gen_graphics::supervisor::State::Recovering
                | gen_graphics::supervisor::State::Unavailable
        ) {
            return None;
        }
        if self.state.screen_off()
            && !matches!(
                event,
                InputEvent::SystemButton(_) | InputEvent::Touch { .. }
            )
        {
            return None;
        }
        let dispatched = timer::microseconds();
        let observed = sample
            .observed_at_us
            .filter(|at| *at <= dispatched)
            .unwrap_or(dispatched);
        self.input_at.get_or_insert(observed);
        let now = dispatched / 1000;
        let device = self.state.device_screen();
        let power = self.state.power_stage();
        let setup = self.state.setup_stage();
        let action = match event {
            InputEvent::SystemButton(button) => self.state.system_button(button, now),
            InputEvent::Touch { x, y, phase } => {
                let point = self.viewport.logical_point(x, y).or_else(|| {
                    if matches!(phase, TouchPhase::Move | TouchPhase::Up)
                        && self.state.horizontal_dragging()
                    {
                        self.viewport.logical_drag_point(x, y)
                    } else {
                        None
                    }
                });
                let (x, y, phase) = match (point, phase) {
                    (_, TouchPhase::Cancel) => (0, 0, Phase::Cancel),
                    (Some((x, y)), p) => (
                        x,
                        y,
                        match p {
                            TouchPhase::Down => Phase::Down,
                            TouchPhase::Move => Phase::Move,
                            TouchPhase::Up => Phase::Up,
                            TouchPhase::Cancel => Phase::Cancel,
                        },
                    ),
                    (None, _) => (0, 0, Phase::Cancel),
                };
                let screen = self.state.screen();
                let modal = self.state.modal();
                let searching = self.state.search_active();
                let privacy = self.state.privacy_page();
                let action = self
                    .state
                    .pointer_sample(x, y, phase, shell, observed / 1000, now);
                if privacy != self.state.privacy_page() {
                    let _ = writeln!(Console, "UI_PRIVACY: {:?}", self.state.privacy_page());
                }
                if screen != self.state.screen()
                    || modal != self.state.modal()
                    || searching != self.state.search_active()
                {
                    let _ = writeln!(
                        Console,
                        "UI: {:?} / {:?} / search={}",
                        self.state.screen(),
                        self.state.modal(),
                        self.state.search_active()
                    );
                }
                action
            }
            InputEvent::KeyPress(code) => {
                let screen = self.state.screen();
                let modal = self.state.modal();
                let searching = self.state.search_active();
                let effect = self.state.key(code, now);
                if screen != self.state.screen()
                    || modal != self.state.modal()
                    || searching != self.state.search_active()
                {
                    let _ = writeln!(
                        Console,
                        "UI: {:?} / {:?} / search={}",
                        self.state.screen(),
                        self.state.modal(),
                        self.state.search_active()
                    );
                }
                effect
            }
        };
        if power != self.state.power_stage() {
            let _ = writeln!(Console, "POWER_MENU: {:?}", self.state.power_stage());
        }
        if device != self.state.device_screen() {
            let _ = writeln!(Console, "DEVICE_SCREEN: {:?}", self.state.device_screen());
        }
        if setup != self.state.setup_stage() {
            let _ = writeln!(Console, "SETUP_STAGE: {:?}", self.state.setup_stage());
        }
        action.and_then(|action| self.apply(action, shell))
    }
    fn apply(&mut self, action: Effect, shell: &Shell) -> Option<App> {
        let now = timer::seconds();
        let session = match action {
            Effect::System(command) => Some(SystemRequest::System(command)),
            Effect::Power(request) => Some(SystemRequest::Power(request)),
            Effect::Lock(locked) => Some(SystemRequest::Lock(locked)),
            Effect::Unlock => Some(SystemRequest::Unlock),
            Effect::Control(Control::Lock) | Effect::Key(Key::Lock) => {
                Some(if shell.policy().locked() && !self.state.secure_storage() {
                    SystemRequest::Unlock
                } else {
                    SystemRequest::Lock(!shell.policy().locked())
                })
            }
            _ => None,
        };
        if let Some(request) = session {
            self.request = Some(request);
            return None;
        }
        if let Effect::Action(command) = action {
            self.request = Some(SystemRequest::Action(command));
            return None;
        }
        if let Effect::AppEvent(id, event) = action {
            self.request = Some(SystemRequest::AppEvent(id, event));
            return None;
        }
        if self.state.secure_storage() {
            let request = match action {
                Effect::AppRule {
                    id,
                    resource,
                    mode,
                    seconds,
                } => Some(SystemRequest::Permission(
                    id,
                    resource,
                    Rule::new(
                        mode,
                        if mode == Mode::Deny || seconds == 0 {
                            None
                        } else {
                            now.checked_add(seconds)
                        },
                    ),
                )),
                Effect::Grant(gen_desktop::data::Field::Application(id, index, _), enabled) => {
                    Some(SystemRequest::FieldGrant(id, index as usize, enabled))
                }
                Effect::Store(intent) => {
                    Some(SystemRequest::Store(intent, self.state.store_request_id()))
                }
                Effect::Uninstall(id) => Some(SystemRequest::Uninstall(id)),
                Effect::Emergency | Effect::Key(Key::Emergency) => Some(SystemRequest::Emergency),
                Effect::Kill { resource, enabled } => Some(SystemRequest::Kill(resource, enabled)),
                Effect::Control(control) if !control.resources().is_empty() => {
                    Some(SystemRequest::Control(control))
                }
                _ => None,
            };
            if let Some(request) = request {
                self.request = Some(request);
                return None;
            }
            // Administrative hotkeys may select visible resources, but cannot
            // grant around the persistent supervisor or unlock its vault.
            if matches!(
                action,
                Effect::Key(Key::Once | Key::Foreground | Key::Always | Key::Deny | Key::Kill)
            ) {
                return None;
            }
        }
        match action {
            Effect::Connect => {
                self.state.notify(
                    if self.state.desktop().account().profile() == Profile::LocalOnly {
                        "Le mode local reste actif, sans compte."
                    } else {
                        "Connexion G-CLOUD indisponible."
                    },
                    timer::milliseconds(),
                );
                let _ = writeln!(Console, "CLOUD: unavailable / no credentials collected");
                return None;
            }
            Effect::ExternalSearch(id) => {
                let request = self.state.search_request(id)?;
                let result = search::submit(
                    self.state.desktop().account(),
                    true,
                    &request,
                    &mut search::UnavailableProvider,
                );
                if let Err(error) = result {
                    self.state.complete_search(id, Err(error));
                }
                let _ = writeln!(Console, "SEARCH: external request blocked / {:?}", result);
                return None;
            }
            Effect::Run(app) => {
                self.state.invalidate();
                return Some(app);
            }
            Effect::Key(Key::Run) => return Some(shell.app()),
            _ => self.request = Some(SystemRequest::Desktop(action)),
        }
        None
    }
    pub fn complete_communication(
        &mut self,
        generation: u64,
        projection: gen_app_contract::communication::Projection,
    ) {
        self.state.complete_communication(generation, projection);
    }
    pub fn defer_communication_cancel(&mut self, generation: u64) {
        self.state.defer_communication_cancel(generation);
    }
    pub fn take_connectivity_input(
        &mut self,
        request: gen_app_contract::connectivity::Request,
    ) -> Option<gen_app_contract::connectivity::SecretInput> {
        self.state.take_connectivity_input(request)
    }
    pub fn public_calls(&mut self, value: gen_app_contract::telephony::PublicCalls) {
        self.state.apply_public_calls(value, timer::milliseconds());
    }
    pub fn complete_call_action(
        &mut self,
        request: gen_ui::calls::Request,
        result: Result<(), gen_hal::connectivity::Failure>,
    ) {
        self.state.complete_call_action(request, result);
    }
    pub fn defer_key_portfolio_cancel(
        &mut self,
        request: gen_app_contract::key_portfolio::Request,
    ) {
        self.state.defer_key_portfolio_cancel(request);
    }
    pub fn key_portfolio(
        &mut self,
        request: gen_app_contract::key_portfolio::Request,
        projection: gen_app_contract::key_portfolio::Projection,
    ) {
        self.state.apply_key_portfolio(request, projection);
    }
    pub fn notifications(
        &mut self,
        value: gen_app_contract::notifications::Projection,
        epoch: u64,
    ) {
        self.state
            .apply_notifications_at(value, epoch, timer::milliseconds());
    }
    pub fn notification_preferences(
        &mut self,
        request: gen_app_contract::notifications::management::Request,
        projection: gen_app_contract::notifications::management::Projection,
        error: Option<gen_app_contract::AppError>,
    ) {
        self.state
            .apply_notification_preferences(request, projection, error);
    }
    pub fn assistant_intent(&mut self, projection: gen_system::assistant::intent::Projection) {
        self.state.apply_assistant_intent(projection);
    }
    pub fn take_assistant_intent_input(
        &mut self,
        request: gen_system::assistant::intent::Request,
    ) -> Option<gen_system::assistant::intent::Input> {
        self.state.take_assistant_intent_input(request)
    }
    pub fn assistant_intent_busy(&mut self, request: gen_system::assistant::intent::Request) {
        let mut projection = gen_system::assistant::intent::Projection::unavailable(request);
        projection.error = Some(gen_system::Error::Busy);
        self.state.apply_assistant_intent(projection);
    }
    pub fn assistant_intent_navigation(
        &mut self,
        request: gen_system::assistant::intent::Request,
        destination: gen_system::assistant::intent::Destination,
    ) {
        self.state
            .assistant_intent_navigation(request, destination, timer::milliseconds());
    }
    pub fn assistant_response(
        &mut self,
        request: gen_system::assistant::Request,
        state: gen_system::assistant::Snapshot,
    ) {
        self.state.apply_assistant_response(request, state);
    }
    pub fn assistant_busy(&mut self, request: gen_system::assistant::Request) {
        let mut state = self.state.assistant_snapshot();
        state.error = Some(gen_system::Error::Busy);
        if request.command == gen_system::assistant::Command::Cancel {
            state.projection = gen_system::assistant::Projection::UNAVAILABLE;
        }
        self.state.apply_assistant_response(request, state);
    }
    pub fn retry_viewport_request(&mut self, request: gen_ui::ViewportRequest) {
        self.state.retry_viewport_request(request);
    }
    pub fn application_request(&self, id: AppId) -> Option<u64> {
        self.state.application_request(id)
    }
    pub fn reject_application_pointer(
        &mut self,
        id: AppId,
        sample: gen_app_contract::scene::segmented::PointerSample,
    ) {
        self.state.reject_application_pointer(id, sample);
    }
    pub fn retry_scroll_request(&mut self, request: gen_ui::ScrollRequest) {
        self.state.retry_scroll_request(request);
    }
    pub fn push_pending(&mut self, count: u8) {
        self.state.apply_push_pending(count);
    }
    pub fn notification_target(&mut self, target: gen_app_contract::notifications::Target) {
        if let Some(effect) = self
            .state
            .open_notification_target(target, timer::milliseconds())
        {
            self.request = Some(SystemRequest::Desktop(effect));
        }
    }
    pub fn connectivity_completed(
        &mut self,
        request: gen_ui::connectivity::Request,
        result: Result<(), gen_hal::connectivity::Failure>,
    ) {
        self.state.connectivity_completed(request, result);
    }
    pub fn connectivity_operation(
        &mut self,
        event: gen_app_contract::connectivity::OperationEvent,
    ) {
        self.state.connectivity_operation(event);
    }
    pub fn connectivity_projection(&mut self, value: &crate::service::connectivity::Projection) {
        self.state.apply_wifi(&value.wifi, value.epoch);
        self.state.apply_bluetooth(&value.bluetooth, value.epoch);
        self.state.apply_usb(&value.usb, value.epoch);
        self.state.apply_telephony(&value.cellular, value.epoch);
    }
    pub fn esim_projection(
        &mut self,
        value: gen_app_contract::connectivity::esim::Snapshot,
        epoch: u64,
    ) {
        self.state.apply_esim(value, epoch);
    }
    pub fn system_projection(&mut self, projection: gen_system::setup::Projection) {
        let _ = writeln!(Console, "SYSTEM_STATE: {:?}", projection.phase);
        self.state
            .system_projection(projection, timer::milliseconds());
    }
    pub fn setup_recovery(&mut self, code: &[u8]) {
        self.state.setup_recovery(code);
    }
    pub fn account_status(&mut self, status: gen_system::account::Status) {
        self.state.account_status(status, timer::milliseconds());
    }
    pub fn system_failed(&mut self) {
        self.state.system_failed(timer::milliseconds());
    }
    pub fn take_system_secrets(
        &mut self,
    ) -> (
        gen_system::credential::Secret,
        gen_system::credential::Secret,
    ) {
        self.state.take_system_secrets()
    }
    pub fn request(&mut self) -> Option<SystemRequest> {
        self.request
            .take()
            .or_else(|| {
                self.state
                    .take_application_event()
                    .map(|(id, event)| SystemRequest::AppEvent(id, event))
            })
            .or_else(|| {
                self.state
                    .take_viewport_request()
                    .map(SystemRequest::Viewport)
            })
            .or_else(|| self.state.take_scroll_request().map(SystemRequest::Scroll))
            .or_else(|| {
                self.state
                    .take_assistant_request()
                    .map(SystemRequest::Desktop)
            })
    }
    pub fn poll_system_controls(&mut self) {
        if self.request.is_none()
            && let Some(effect) = self.state.take_deferred_effect()
        {
            self.request = Some(match effect {
                Effect::Lock(value) => SystemRequest::Lock(value),
                Effect::System(command) => SystemRequest::System(command),
                Effect::Kill { resource, enabled } => SystemRequest::Kill(resource, enabled),
                Effect::AppRule {
                    id,
                    resource,
                    mode,
                    seconds,
                } => SystemRequest::Permission(
                    id,
                    resource,
                    Rule::new(
                        mode,
                        if mode == Mode::Deny || seconds == 0 {
                            None
                        } else {
                            Some(timer::seconds().saturating_add(seconds))
                        },
                    ),
                ),
                _ => SystemRequest::Desktop(effect),
            });
        }
        if self.request.is_none()
            && let Some(effect) = self.state.take_communication_request()
        {
            self.request = Some(SystemRequest::Desktop(effect));
        }
        if self.request.is_none()
            && let Some(Effect::Lock(true)) = self.state.poll_device(timer::milliseconds())
        {
            self.request = Some(SystemRequest::Lock(true));
        }
    }
    pub fn power_prepared(&mut self, request: gen_system::power::Request) {
        self.state.power_prepared(request, timer::milliseconds());
    }
    #[cfg(feature = "runtime-lab")]
    pub fn qualification_context(&self) -> (u8, u8, bool) {
        use gen_ui::PowerStage;
        let power = match self.state.power_stage() {
            None => 0,
            Some(PowerStage::Menu) => 1,
            Some(PowerStage::Confirm(_)) => 2,
            Some(PowerStage::Preparing(_)) => 3,
            Some(PowerStage::Failed(_)) => 4,
        };
        (
            power,
            self.pending_frames.iter().filter(|p| p.is_some()).count() as u8,
            self.presentation_pending,
        )
    }
    #[cfg(feature = "runtime-lab")]
    pub fn qualification_power_preparing(&self) -> bool {
        matches!(
            self.state.power_stage(),
            Some(gen_ui::PowerStage::Preparing(_))
        )
    }
    #[cfg(feature = "runtime-lab")]
    pub fn qualification_abort(
        &mut self,
        shell: &Shell,
    ) -> Result<bool, ogen_device_lab_agent::runtime::Failure> {
        use gen_ui::PowerStage;
        use ogen_device_lab_agent::runtime::{Failure, Step};
        // Let an already issued command finish. Never replace a live service
        // request or retry a failed/uncertain durable power transaction.
        if self.request.is_some() {
            return Ok(false);
        }
        match self.state.power_stage() {
            Some(PowerStage::Preparing(_)) => Ok(true),
            Some(PowerStage::Failed(_)) => Err(Failure::PowerRequest),
            _ => self
                .qualification_step(Step::Shutdown, shell)
                .map(|()| true),
        }
    }
    #[cfg(feature = "runtime-lab")]
    pub fn qualification_step(
        &mut self,
        step: ogen_device_lab_agent::runtime::Step,
        shell: &Shell,
    ) -> Result<(), ogen_device_lab_agent::runtime::Failure> {
        use ogen_device_lab_agent::runtime::{Failure, Step};
        if self.request.is_some() {
            return Err(Failure::PendingRequest);
        }
        let now = timer::milliseconds();
        match step {
            Step::Sleep | Step::Wake => {
                let asleep = self.state.screen_off();
                if asleep != (step == Step::Wake) {
                    return Err(if step == Step::Wake {
                        Failure::ExpectedAsleep
                    } else {
                        Failure::ExpectedAwake
                    });
                }
                if let Some(effect) = self.state.system_button(gen_hal::SystemButton::Power, now) {
                    self.apply(effect, shell);
                }
            }
            Step::Restart | Step::Shutdown => {
                // The real power request closes services, revokes private
                // resources, presents its cover and reaches the shared drains.
                self.state.open_power_menu(now);
                let action = if step == Step::Restart {
                    gen_system::power::Action::Restart
                } else {
                    gen_system::power::Action::Shutdown
                };
                self.state
                    .activate(gen_ui::Action::PowerChoose(action), now);
                let Some(effect) = self.state.activate(gen_ui::Action::PowerConfirm, now) else {
                    return Err(Failure::PowerRequest);
                };
                self.apply(effect, shell);
            }
        }
        Ok(())
    }
    pub fn power_request_failed(
        &mut self,
        request: gen_system::power::Request,
        why: gen_system::power::Failure,
    ) {
        self.state
            .power_request_failed(request, why, timer::milliseconds());
    }
    pub fn power_handoff(&mut self) -> Option<gen_system::power::Request> {
        if self.presentation_pending || self.pending_frames.iter().any(Option::is_some) {
            return None;
        }
        self.state.take_power_handoff(timer::milliseconds())
    }
    pub fn power_hardware_failed(
        &mut self,
        why: gen_system::power::Failure,
        graphics_retired: bool,
    ) {
        if graphics_retired && self.gpu_ready {
            // A refused electrical shutdown can return to its locked error
            // view, but the GPU lease has already been retired permanently.
            self.graphics = gen_graphics::supervisor::GraphicsSupervisor::new();
            self.graphics.activated(false);
            self.gpu_ready = false;
            self.backend_name = "cpu-recovery";
            self.gpu_visible_epoch = None;
            self.pending_frames = [None; 2];
            self.presentation_pending = false;
            self.scene.invalidate();
            self.prepared_scene = None;
            self.pixels.fill(0);
        }
        self.state.power_failed(why, timer::milliseconds());
    }
    pub fn take_secret(&mut self, out: &mut [u8; 128]) -> usize {
        self.state.take_secret(out)
    }
    pub fn unlock_prompt(&mut self) {
        self.state.lock_prompt(timer::milliseconds());
        // lock_prompt retires every private UI owner and keeps only expurgated
        // notification metadata. Retire queued scene content at the same
        // boundary, without applying the stronger general-revocation erase.
        self.retire_private_scene();
        let _ = writeln!(Console, "DEVICE_SCREEN: {:?}", self.state.device_screen());
    }
    pub fn revoke_action_content(&mut self) {
        self.state.revoke_action_content(timer::milliseconds());
        self.commands.fill(gen_graphics::Command::EMPTY);
        self.scene.invalidate();
        self.prepared_scene = None;
    }
    pub fn revoke_private_content(&mut self) {
        self.state.revoke_private_content(timer::milliseconds());
        self.retire_private_scene();
    }
    fn retire_private_scene(&mut self) {
        self.commands.fill(gen_graphics::Command::EMPTY);
        self.scene.invalidate();
        self.prepared_scene = None;
    }
    pub fn unlocked(&mut self) {
        self.state.session_opened(timer::milliseconds());
        let _ = writeln!(Console, "DEVICE_SCREEN: Session");
    }
    pub fn restore_preferences(&mut self, bytes: &[u8]) -> Result<(), gen_app_contract::AppError> {
        self.state.restore_preferences(bytes)
    }
    pub fn preferences_revision(&self) -> (u64, bool, bool) {
        self.state.preferences_revision()
    }
    pub fn acknowledge_preferences(&mut self, revision: (u64, bool, bool)) {
        self.preferences_saved = Some(revision);
        if self.state.preferences_revision() == revision {
            self.preferences_pending = None;
        }
    }
    pub fn preferences_saved(&mut self) {
        self.preferences_saved = Some(self.state.preferences_revision());
        self.preferences_pending = None;
    }
    pub fn preferences_due(&mut self, force: bool) -> bool {
        let Some(saved) = self.preferences_saved else {
            return false;
        };
        let revision = self.state.preferences_revision();
        if revision == saved {
            self.preferences_pending = None;
            return false;
        }
        let now = timer::milliseconds();
        if self
            .preferences_pending
            .is_none_or(|(stamp, _)| stamp != revision)
        {
            self.preferences_pending = Some((revision, now));
        }
        force
            || self
                .preferences_pending
                .is_some_and(|(_, at)| now.saturating_sub(at) >= 500)
    }
    pub fn encode_preferences(&self, out: &mut [u8; gen_desktop::preferences::MAX_BYTES]) -> usize {
        self.state.encode_preferences(out)
    }
    pub fn notify(&mut self, text: &'static str) {
        self.state.notify(text, timer::milliseconds());
    }
    pub fn complete_application_vectors(
        &mut self,
        id: AppId,
        request: u64,
        scene: AppScene,
        assets: Option<gen_app_contract::vector::Assets>,
    ) {
        self.state
            .complete_application_vectors(id, request, scene, assets, timer::milliseconds());
    }
    pub fn complete_application_shared(
        &mut self,
        id: AppId,
        scene_request: u64,
        scene: alloc::sync::Arc<gen_app_contract::scene::segmented::SceneSet>,
        assets: Option<gen_app_contract::vector::Assets>,
    ) {
        self.state.complete_application_shared(
            id,
            scene_request,
            scene,
            assets,
            timer::milliseconds(),
        );
    }
    pub fn apply_project_connections(
        &mut self,
        projection: gen_app_contract::project_connections::Projection,
    ) -> bool {
        self.state.apply_project_connections(projection)
    }
    pub fn show_project_credentials(
        &mut self,
        request: gen_app_contract::project_credentials::Request,
    ) -> bool {
        self.state
            .show_project_credentials(request, timer::milliseconds())
    }
    pub fn finish_project_credentials(&mut self, token: u64, epoch: u64) -> bool {
        self.state
            .finish_project_credentials(token, epoch, timer::milliseconds())
    }
    pub fn retry_project_credentials(&mut self, token: u64, epoch: u64) -> bool {
        self.state
            .retry_project_credentials(token, epoch, timer::milliseconds())
    }
    pub fn take_project_credential_secrets(
        &mut self,
        command: gen_app_contract::project_credentials::Command,
    ) -> Option<gen_ui::ProjectCredentialSecrets> {
        self.state.take_project_credential_secrets(command)
    }
    pub fn show_project_review(
        &mut self,
        review: gen_app_contract::project_review::Review,
    ) -> bool {
        self.state
            .show_project_review(review, timer::milliseconds())
    }
    pub fn finish_project_review(&mut self, token: u64, epoch: u64) -> bool {
        self.state
            .finish_project_review(token, epoch, timer::milliseconds())
    }
    pub fn retry_project_review(&mut self, token: u64, epoch: u64) -> bool {
        self.state
            .retry_project_review(token, epoch, timer::milliseconds())
    }

    pub fn fail_application(&mut self, id: AppId, request: u64) {
        self.state
            .fail_application(id, request, timer::milliseconds());
    }
    pub fn action_review(&mut self, review: Option<gen_app_contract::actions::ReviewView>) {
        self.state.action_review(review, timer::milliseconds());
    }
    pub fn action_grants(&mut self, grants: &[gen_app_contract::actions::GrantSummary]) {
        self.state.set_action_grants(grants);
    }
    pub fn application_visible(&self) -> bool {
        self.state.application_visible()
    }
    pub fn store_visible(&self) -> bool {
        self.state.store_visible()
    }
    pub fn store_catalogue(&mut self, request: u64, page: gen_app_contract::store::Catalogue) {
        self.state
            .store_catalogue(request, page, timer::milliseconds());
    }
    pub fn store_busy(&mut self, request: u64, busy: bool) {
        self.state.store_busy(request, busy, timer::milliseconds());
    }
    pub fn store_review(&mut self, request: u64, review: gen_app_contract::store::PackageReview) {
        self.state
            .store_review(request, review, timer::milliseconds());
    }
    pub fn console_changed(&mut self, line: &str, shell: &Shell) {
        if !self.state.secure_storage() {
            match gen_shell::parse(line) {
                Ok(Command::Lock(true)) => self.unlock_prompt(),
                Ok(Command::Lock(false)) if !shell.policy().locked() => self.unlocked(),
                _ => {}
            }
        }
        if matches!(
            gen_shell::parse(line),
            Ok(Command::Select(_)
                | Command::Allow(..)
                | Command::Deny
                | Command::App(_)
                | Command::Kill(_))
        ) {
            self.state.navigate(Screen::Privacy, timer::milliseconds());
        }
        self.changed(
            shell,
            !matches!(
                gen_shell::parse(line),
                Ok(Command::Help | Command::Status | Command::Audit)
            ),
        );
    }
}
