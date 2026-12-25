//! UI shared by the OS and host preview. Rendering and gestures never allocate;
//! bounded application scenes are retained only while their tasks are alive.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod app_icons;
mod application_cache;
mod damage;
pub use application_cache::ApplicationStats;
pub use damage::DamageSet;
mod brand;
pub mod calls;
mod components;
pub mod composition;
#[cfg(test)]
mod compositor_tests;
pub mod connectivity;
pub mod controls_layout;
pub mod effects;
pub mod gpu_assets;
pub mod gpu_scene;
mod icons;
pub mod keyboard;
pub mod launcher_space;
pub mod layout;
pub mod library_layout;
mod materials;
pub mod navigation;
pub mod open_tasks;
mod raster;
pub mod search_layout;
#[cfg(test)]
mod security_retirement_tests;
mod security_views;
pub mod settings;
mod state;
mod task_surfaces;
mod theme;
pub mod typography;
mod vectors;
mod view_model;
mod views;

pub use effects::CACHE_PIXELS;
pub use raster::{
    Backdrop, BackdropClass, Canvas, MaterialBackdrop, OPTICAL_CACHE_WORDS, OpticalCache,
    OpticalCacheStats, Rect,
};
pub use state::assistant_intent::Control as AssistantIntentControl;
pub use state::desktop_windows::{ScrollRequest, ViewportRequest};
pub use state::key_portfolio::Control as KeyPortfolioControl;
pub use state::notifications::Control as NotificationControl;
pub use state::project_connections::Control as ProjectConnectionControl;
pub use state::project_credentials::{
    Control as ProjectCredentialControl, Secrets as ProjectCredentialSecrets,
};
pub use state::{
    Action, AppMount, AuthenticationFeedback, AuthenticationStatus, DeviceScreen, Effect, Modal,
    Phase, PowerStage, PresentedApp, PrivacyPage, Screen, UiState, scroll::Scroll,
};
pub use state::{AppMenuAction, OrbitAction};
pub use typography::Font;
pub use view_model::feedback;
pub const WIDTH: usize = gen_hal::display::ACTIVE.logical_width;
pub const HEIGHT: usize = gen_hal::display::ACTIVE.logical_height;
pub const PIXELS: usize = WIDTH * HEIGHT;
pub const LENS_DAMAGE: Rect = Rect::new(160, layout::CENTER.y - 24, 160, 160);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
// A fixed 16-region value costs at most264 bytes; boxing would allocate on
// every regional frame. This geometry contains no private pixel or text.
#[allow(clippy::large_enum_variant)]
pub enum FrameDamage {
    Full,
    Region(Rect),
    Regions(DamageSet),
}
const _: () = assert!(core::mem::size_of::<FrameDamage>() <= 264);
impl FrameDamage {
    pub fn bounds(self) -> Option<Rect> {
        match self {
            Self::Full => None,
            Self::Region(r) => Some(r),
            Self::Regions(r) => r.bounds(),
        }
    }
}
#[derive(Clone, Copy, Default, Debug)]
pub struct RenderStats {
    pub frames: u64,
    pub partial_frames: u64,
    pub backdrop_blurs: u64,
    pub wallpaper_builds: u64,
}
#[derive(Clone, Copy, Eq, PartialEq)]
struct BackdropKey {
    visual: gen_desktop::appearance::Visual,
    wallpaper_offset: gen_graphics::wallpaper::Offset,
    class: BackdropClass,
    presentation: u64,
    policy: u64,
    publications: u64,
    second: u64,
    minute: Option<u64>,
}
impl BackdropKey {
    fn new(ui: &UiState, shell: &gen_shell::Shell, now: u64) -> Self {
        Self {
            visual: ui.source_visual(),
            wallpaper_offset: ui.wallpaper_offset(now),
            class: composition::material_backdrop_class(ui),
            presentation: ui.revision,
            policy: shell.policy().audit().newest(0).map_or(0, |e| e.sequence),
            publications: shell.publication_revision(),
            second: if matches!(ui.screen, Screen::Widgets | Screen::Privacy) {
                now / 1000
            } else {
                0
            },
            minute: ui.status.utc_seconds.map(|s| s / 60),
        }
    }
}
/// One owner for the shared full-size composition buffer. Replacing its
/// contents cannot leave another kind of cached source marked as valid.
#[derive(Clone, Copy, Eq, PartialEq)]
enum CachedSource {
    Empty,
    DesktopScanout,
    Sheet(BackdropKey),
    Window(BackdropKey),
}
pub struct Renderer<'a> {
    wallpaper_palette: gen_desktop::appearance::Palette,
    wallpaper_dirty: bool,
    wallpaper: &'a mut [u32],
    frost: &'a mut [u32],
    modal: &'a mut [u32],
    small: &'a mut [u32],
    scratch: &'a mut [u32],
    task_pixels: &'a mut [u32],
    optical: OpticalCache<'a>,
    /// The reserved menu buffer retains its sharp scene; `modal` holds the filtered counterpart.
    menu_source: bool,
    lock_surface: bool,
    source: CachedSource,
    last_frame: Option<BackdropKey>,
    desktop_frame: bool,
    stats: RenderStats,
    graphics: gen_system::graphics::Mode,
}
impl<'a> Renderer<'a> {
    pub fn new(memory: &'a mut [u32]) -> Option<Self> {
        if memory.len() < CACHE_PIXELS {
            return None;
        }
        let (wallpaper, rest) = memory.split_at_mut(PIXELS);
        let (frost, rest) = rest.split_at_mut(PIXELS);
        let (modal, rest) = rest.split_at_mut(PIXELS);
        let (small, rest) = rest.split_at_mut(effects::SMALL_PIXELS);
        let (scratch, rest) = rest.split_at_mut(effects::SMALL_PIXELS);
        let (_reserved_lens, rest) = rest.split_at_mut(effects::LENS_CACHE_PIXELS);
        let (task_pixels, rest) = rest.split_at_mut(task_surfaces::CACHE);
        let optical = OpticalCache::new(rest)?;
        effects::wallpaper(wallpaper);
        effects::blur(wallpaper, frost, small, scratch);
        Some(Self {
            wallpaper_palette: gen_desktop::appearance::Palette::ORIGINAL,
            wallpaper_dirty: false,
            wallpaper,
            frost,
            modal,
            small,
            scratch,
            task_pixels,
            optical,
            menu_source: false,
            lock_surface: false,
            source: CachedSource::Empty,
            last_frame: None,
            desktop_frame: false,
            stats: RenderStats {
                frames: 0,
                partial_frames: 0,
                backdrop_blurs: 1,
                wallpaper_builds: 1,
            },
            graphics: gen_system::graphics::Mode::Maximum,
        })
    }
    pub fn wallpaper_pixels(&self) -> &[u32] {
        self.wallpaper
    }
    /// Retire private cached pixels without composing from an obsolete Shell.
    /// Public wallpaper/material geometry remain available for the cover.
    pub fn retire_private_pixels(&mut self) {
        self.desktop_frame = false;
        self.modal.fill(0);
        self.small.fill(0);
        self.scratch.fill(0);
        self.task_pixels.fill(0);
        self.source = CachedSource::Empty;
        self.last_frame = None;
        self.menu_source = false;
        self.lock_surface = true;
    }
    /// Palette changes are rare staging work; gestures only translate these
    /// already-owned pixels. GPU hosts upload them once before the next scene.
    pub fn prepare_wallpaper(&mut self, palette: gen_desktop::appearance::Palette) -> bool {
        if self.wallpaper_palette == palette {
            return false;
        }
        effects::wallpaper_palette(self.wallpaper, palette);
        self.stats.wallpaper_builds = self.stats.wallpaper_builds.saturating_add(1);
        self.wallpaper_palette = palette;
        self.wallpaper_dirty = true;
        // Preserve private ownership until its normal erasure/replacement.
        // The complete palette key prevents reuse of an old composition.
        self.last_frame = None;
        true
    }
    pub fn wallpaper_palette(&self) -> gen_desktop::appearance::Palette {
        self.wallpaper_palette
    }
    pub fn stats(&self) -> RenderStats {
        self.stats
    }
    /// Invalidate scene reuse without changing UI input, routes or animation.
    /// The next requested frame redraws the full canvas and rebuilds any window
    /// or sheet source. Geometry-only optical caches keep their validated keys.
    /// Source ownership survives until its normal private-pixel erasure point.
    /// Use this for a reconstruction reference; `UiState::invalidate` also
    /// cancels interactions and therefore changes a running gesture trace.
    pub fn invalidate_scene_cache(&mut self) {
        self.last_frame = None;
        self.desktop_frame = false;
    }
    /// Compatibility adapter for hosts that always save a complete logical frame.
    pub fn render(
        &mut self,
        pixels: &mut [u32],
        ui: &mut UiState,
        shell: &gen_shell::Shell,
        now: u64,
    ) -> bool {
        self.render_frame(pixels, ui, shell, now).is_some()
    }
    /// The caller retains the previous logical frame between calls. Local
    /// damage may reuse that frame; security covers force a full composition.
    pub fn render_frame(
        &mut self,
        pixels: &mut [u32],
        ui: &mut UiState,
        shell: &gen_shell::Shell,
        now: u64,
    ) -> Option<FrameDamage> {
        self.render_frame_with_kernel(pixels, ui, shell, now, &gen_graphics::cpu::Portable)
    }
    pub fn render_frame_with_kernel(
        &mut self,
        pixels: &mut [u32],
        ui: &mut UiState,
        shell: &gen_shell::Shell,
        now: u64,
        kernel: &dyn gen_graphics::cpu::Kernel,
    ) -> Option<FrameDamage> {
        self.render_cpu(pixels, ui, shell, now, kernel, false)
    }
    /// Dedicated CPU scanout path. An empty regional update means that the
    /// visual contents are identical; security covers still force full output.
    pub fn render_scanout(
        &mut self,
        pixels: &mut [u32],
        ui: &mut UiState,
        shell: &gen_shell::Shell,
        now: u64,
        kernel: &dyn gen_graphics::cpu::Kernel,
    ) -> Option<FrameDamage> {
        self.render_cpu(pixels, ui, shell, now, kernel, true)
    }
    fn render_cpu(
        &mut self,
        pixels: &mut [u32],
        ui: &mut UiState,
        shell: &gen_shell::Shell,
        now: u64,
        kernel: &dyn gen_graphics::cpu::Kernel,
        scanout: bool,
    ) -> Option<FrameDamage> {
        ui.sync_applications(shell);
        ui.advance(now);
        self.prepare_wallpaper(ui.desktop.appearance().wallpaper);
        let mode = ui.graphics_mode();
        let mode_changed = self.graphics != mode;
        if mode_changed || self.wallpaper_dirty {
            self.desktop_frame = false;
            match mode {
                gen_system::graphics::Mode::Maximum => effects::blur_with_kernel(
                    self.wallpaper,
                    self.frost,
                    self.small,
                    self.scratch,
                    kernel,
                ),
                gen_system::graphics::Mode::Balanced => effects::balanced_blur_with_kernel(
                    self.wallpaper,
                    self.frost,
                    self.small,
                    self.scratch,
                    kernel,
                ),
                gen_system::graphics::Mode::Low => self.frost.copy_from_slice(self.wallpaper),
            }
            self.graphics = mode;
            self.wallpaper_dirty = false;
            self.last_frame = None;
            if mode_changed {
                self.source = CachedSource::Empty;
                self.task_pixels.fill(0);
                self.modal.fill(0);
                self.menu_source = false;
            }
            if !mode.minimal_motion() {
                self.stats.backdrop_blurs = self.stats.backdrop_blurs.saturating_add(1);
            }
        }
        if ui.session_covered() && !self.lock_surface {
            self.retire_private_pixels();
        }
        let mut c = Canvas::new(pixels, WIDTH, HEIGHT)?
            .with_cpu_kernel(kernel)
            .with_optical_cache(&self.optical)
            .with_graphics_mode(mode)
            .with_material_backdrop(MaterialBackdrop::new(
                Backdrop::Pixels(self.wallpaper),
                Backdrop::Pixels(self.frost),
            ))
            .with_material_options(
                ui.desktop.glass_refraction(),
                ui.animating(now) || ui.interacting(),
            )
            .with_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
        if ui.session_covered() {
            self.desktop_frame = false;
            if ui.screen_off() {
                c.round_rect(layout::CANVAS, 0, 0, 255);
            } else {
                c.copy(&*self.wallpaper);
                views::lock_screen(&mut c, ui, now, Backdrop::Pixels(self.frost));
                self.brightness(&mut c, ui);
            }
            ui.presented(now);
            self.stats.frames = self.stats.frames.saturating_add(1);
            return Some(FrameDamage::Full);
        }
        self.lock_surface = false;
        if ui.desktop_composition() {
            let retained = self.desktop_frame && self.source == CachedSource::DesktopScanout;
            if self.source == CachedSource::DesktopScanout && !scanout {
                self.modal.fill(0);
            }
            if scanout && self.menu_source {
                self.task_pixels[..PIXELS].fill(0);
                self.menu_source = false;
            }
            self.source = CachedSource::Empty;
            self.last_frame = None;
            let mut damage = ui.desktop_damage();
            if self.desktop_frame
                && damage.is_empty()
                && let Some(bounds) = ui.apps_slide_damage(now)
            {
                damage.add(bounds);
            }
            let partial = self.desktop_frame
                && !damage.is_full()
                && !damage.is_empty()
                && (layout::desktop::ENABLED || !ui.animating(now));
            let mut regions = damage;
            if !partial {
                regions = DamageSet::empty();
                regions.add(layout::CANVAS);
            }
            for region in regions.regions() {
                c.set_clip(*region);
                views::desktop_windows::draw(
                    &mut c,
                    ui,
                    shell,
                    now,
                    Backdrop::Pixels(self.wallpaper),
                    Backdrop::Pixels(self.frost),
                );
                views::chrome(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
                views::lock_handoff(
                    &mut c,
                    ui,
                    now,
                    Backdrop::Pixels(self.wallpaper),
                    Backdrop::Pixels(self.frost),
                );
                self.brightness(&mut c, ui);
            }
            self.desktop_frame = true;
            ui.presented(now);
            self.stats.frames = self.stats.frames.saturating_add(1);
            if partial {
                self.stats.partial_frames = self.stats.partial_frames.saturating_add(1);
            }
            if scanout {
                // Desktop paints its overlays from the wallpaper pair. Its
                // otherwise idle sheet buffer can have one exclusive owner here.
                self.source = CachedSource::DesktopScanout;
                if retained {
                    let mut changed = DamageSet::empty();
                    for &region in regions.regions() {
                        damage::update_scanout(self.modal, c.pixels(), region, &mut changed);
                    }
                    return Some(if changed.is_full() {
                        FrameDamage::Full
                    } else {
                        FrameDamage::Regions(changed)
                    });
                }
                self.modal.copy_from_slice(&c.pixels()[..PIXELS]);
                return Some(FrameDamage::Full);
            }
            if partial {
                return Some(FrameDamage::Regions(damage));
            }
            return Some(FrameDamage::Full);
        }
        if self.source == CachedSource::DesktopScanout {
            self.modal.fill(0);
            self.source = CachedSource::Empty;
        }
        self.desktop_frame = false;
        if self.last_frame.is_some()
            && !ui.lock_handoff_active(now)
            && matches!(ui.modal, Some(Modal::Application(_)))
            && let Some(damage) = ui.application_damage(now)
        {
            c.set_clip(damage);
            if let Some(Modal::Application(id)) = ui.modal {
                views::application::window_scene(&mut c, ui, id, ui.app_scene.as_ref(), now, true);
            }
            // System overlays own the pixels above the application. Repaint
            // them through the same damage clip, in the normal painter order.
            views::chrome(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
            views::lock_handoff(
                &mut c,
                ui,
                now,
                Backdrop::Pixels(self.wallpaper),
                Backdrop::Pixels(self.frost),
            );
            self.brightness(&mut c, ui);
            self.last_frame = Some(BackdropKey::new(ui, shell, now));
            ui.presented(now);
            self.stats.frames = self.stats.frames.saturating_add(1);
            self.stats.partial_frames = self.stats.partial_frames.saturating_add(1);
            return Some(FrameDamage::Region(damage));
        }
        if self.last_frame.is_some()
            && !ui.lock_handoff_active(now)
            && let Some(damage) = ui.vector_damage(now)
        {
            c.set_clip(damage);
            // Application windows own an opaque base sampled from the public
            // frost. Recompose exactly the same source inside the damage clip.
            views::modal(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
            views::chrome(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
            views::lock_handoff(
                &mut c,
                ui,
                now,
                Backdrop::Pixels(self.wallpaper),
                Backdrop::Pixels(self.frost),
            );
            self.brightness(&mut c, ui);
            ui.presented(now);
            self.stats.frames = self.stats.frames.saturating_add(1);
            self.stats.partial_frames = self.stats.partial_frames.saturating_add(1);
            return Some(FrameDamage::Region(damage));
        }
        let key = BackdropKey::new(ui, shell, now);
        let app_menu = matches!(ui.modal, Some(Modal::AppMenu(_) | Modal::OrbitEditor));
        let private_controls = composition::private_controls(ui);
        if self.menu_source
            && !private_controls
            && matches!(
                ui.modal,
                None | Some(Modal::Controls | Modal::Communication | Modal::Application(_))
            )
        {
            self.task_pixels[..PIXELS].fill(0);
            self.modal.fill(0);
            self.menu_source = false;
            self.source = CachedSource::Empty;
        }
        if ui.window_compositing() && ui.modal != Some(Modal::Controls) {
            let presentation = ui.window_presentation(now);
            if presentation.content_alpha > 0
                && (self.last_frame.is_none() || self.source != CachedSource::Window(key))
            {
                let mut window = Canvas::new(self.modal, WIDTH, HEIGHT)?
                    .with_cpu_kernel(kernel)
                    .with_optical_cache(&self.optical)
                    .with_graphics_mode(mode)
                    .with_material_backdrop(MaterialBackdrop::new(
                        Backdrop::Pixels(self.wallpaper),
                        Backdrop::Pixels(self.frost),
                    ))
                    .with_material_options(
                        ui.desktop.glass_refraction(),
                        ui.animating(now) || ui.interacting(),
                    )
                    .with_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
                if composition::WindowBase::for_modal(ui.modal)
                    == composition::WindowBase::Wallpaper
                {
                    window.copy(&*self.wallpaper);
                }
                views::window(&mut window, ui, shell, now, Backdrop::Pixels(self.frost));
                self.source = CachedSource::Window(key);
            }
            let destination = ui.launcher_return().destination;
            let style = composition::BackdropStyle::page(
                ui.window_background().index().unwrap_or(1) * 1024,
            )
            .communication(if destination.modal == Some(Modal::Communication) {
                1024
            } else {
                0
            });
            paint_wallpaper(&mut c, self.wallpaper, Backdrop::Pixels(self.frost), style);
            views::window_background(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
            if presentation.content_alpha > 0 {
                c.opacity = presentation.content_alpha;
                views::window_shadow(&mut c, ui, now, presentation.bounds, presentation.radius);
                c.surface(
                    presentation.bounds,
                    Backdrop::Pixels(self.modal),
                    layout::tasks::WINDOW,
                    presentation.radius,
                );
                c.opacity = 255;
            }
            views::icon_transition(&mut c, ui, presentation);
            views::chrome(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
            views::lock_handoff(
                &mut c,
                ui,
                now,
                Backdrop::Pixels(self.wallpaper),
                Backdrop::Pixels(self.frost),
            );
            self.brightness(&mut c, ui);
            ui.presented(now);
            self.last_frame = Some(key);
            self.stats.frames = self.stats.frames.saturating_add(1);
            return Some(FrameDamage::Full);
        }
        if matches!(self.source, CachedSource::Window(_)) {
            self.modal.fill(0);
            self.source = CachedSource::Empty;
        }
        let controls = ui.modal == Some(Modal::Controls);
        let communication = ui.modal == Some(Modal::Communication);
        let application = matches!(ui.modal, Some(Modal::Application(_)));
        let needs_base =
            composition::WindowBase::for_modal(ui.modal) == composition::WindowBase::Wallpaper;
        let style = composition::BackdropStyle::page(ui.page_position(now))
            .communication(if communication { ui.progress(now) } else { 0 })
            .controls(if controls { ui.progress(now) } else { 0 });
        // Private sheets and Controls over a window retain one source pair.
        // Launcher Controls keep their public, translated composition.
        if ui.modal.is_some()
            && (!controls || private_controls)
            && !communication
            && !application
            && (self.last_frame.is_none() || self.source != CachedSource::Sheet(key))
        {
            c.set_visual(ui.source_visual(), ui.wallpaper_offset(now));
            if private_controls {
                if composition::WindowBase::for_modal(ui.covered_modal())
                    == composition::WindowBase::Wallpaper
                {
                    paint_wallpaper(
                        &mut c,
                        self.wallpaper,
                        Backdrop::Pixels(self.frost),
                        composition::controls_source_style(ui),
                    );
                }
                paint_controls_source(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
            } else if !mode.minimal_motion() || app_menu {
                paint_wallpaper(&mut c, self.wallpaper, Backdrop::Pixels(self.frost), style);
                paint_pages(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
            }
            c.set_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
            self.task_pixels[..PIXELS].copy_from_slice(c.pixels());
            self.menu_source = true;
            if mode.minimal_motion() || (private_controls && ui.high_contrast) {
                // No unfiltered app text underneath a translucent sheet. The
                // public wallpaper preserves glass legibility without a blur.
                self.modal.copy_from_slice(self.frost);
            } else if ui.high_contrast {
                self.modal.copy_from_slice(c.pixels());
            } else if mode == gen_system::graphics::Mode::Balanced {
                effects::balanced_blur_with_kernel(
                    c.pixels(),
                    self.modal,
                    self.small,
                    self.scratch,
                    kernel,
                );
                self.stats.backdrop_blurs = self.stats.backdrop_blurs.saturating_add(1);
            } else {
                effects::blur_with_kernel(c.pixels(), self.modal, self.small, self.scratch, kernel);
                self.stats.backdrop_blurs = self.stats.backdrop_blurs.saturating_add(1);
            }
            self.source = CachedSource::Sheet(key);
        }
        if needs_base
            && !private_controls
            && (ui.modal.is_none() || controls || communication || application)
        {
            paint_wallpaper(&mut c, self.wallpaper, Backdrop::Pixels(self.frost), style);
            paint_pages(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
        }
        if application {
            views::modal(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
            self.source = CachedSource::Empty;
        } else if app_menu {
            c.set_material_backdrop(Some(composition::sheet_backdrop(
                ui,
                MaterialBackdrop::new(
                    Backdrop::Pixels(&self.task_pixels[..PIXELS]),
                    Backdrop::Pixels(self.modal),
                ),
            )));
            c.copy(&self.task_pixels[..PIXELS]);
            c.round_rect(layout::CANVAS, 0, 0, (ui.progress(now) * 66 / 1024) as u8);
            views::modal(&mut c, ui, shell, now, Backdrop::Pixels(self.modal));
        } else if controls {
            if private_controls {
                let pair = MaterialBackdrop::new(
                    Backdrop::Pixels(&self.task_pixels[..PIXELS]),
                    Backdrop::Pixels(self.modal),
                );
                c.set_material_backdrop(Some(composition::sheet_backdrop(ui, pair)));
                composition::controls_backdrop(&mut c, pair, ui.progress(now));
                views::modal(&mut c, ui, shell, now, pair.filtered);
            } else {
                views::modal(&mut c, ui, shell, now, Backdrop::Pixels(self.frost));
            }
        } else if ui.modal.is_some() && !communication {
            c.set_material_backdrop(Some(composition::sheet_backdrop(
                ui,
                MaterialBackdrop::new(
                    Backdrop::Pixels(&self.task_pixels[..PIXELS]),
                    Backdrop::Pixels(self.modal),
                ),
            )));
            let p = ui.progress(now);
            c.copy(&*self.modal);
            c.round_rect(
                Rect::new(0, 0, WIDTH as i32, HEIGHT as i32),
                0,
                theme::DEEP,
                (p * 116 / 1024) as u8,
            );
            c.offset_y = ((1024 - p)
                * if ui.modal == Some(Modal::Communication) {
                    (HEIGHT as i32 - layout::HEADER_HEIGHT) as u32
                } else {
                    64
                }
                / 1024) as i32;
            c.opacity = (p * 255 / 1024) as u8;
            views::modal(&mut c, ui, shell, now, Backdrop::Pixels(self.modal));
        } else {
            self.source = CachedSource::Empty;
        }
        if !private_controls {
            c.set_material_backdrop(Some(MaterialBackdrop::new(
                Backdrop::Pixels(self.wallpaper),
                Backdrop::Pixels(self.frost),
            )));
        }
        c.offset_x = 0;
        c.offset_y = 0;
        c.opacity = 255;
        views::inline_keyboard(&mut c, ui, now, Backdrop::Pixels(self.frost));
        views::chrome(
            &mut c,
            ui,
            shell,
            now,
            Backdrop::Pixels(if private_controls {
                self.modal
            } else {
                self.frost
            }),
        );
        views::lock_handoff(
            &mut c,
            ui,
            now,
            Backdrop::Pixels(self.wallpaper),
            Backdrop::Pixels(self.frost),
        );
        self.brightness(&mut c, ui);
        ui.presented(now);
        self.last_frame = Some(key);
        self.stats.frames = self.stats.frames.saturating_add(1);
        Some(FrameDamage::Full)
    }
    fn brightness(&self, c: &mut Canvas<'_>, ui: &UiState) {
        if !ui.native_brightness && ui.desktop.brightness() < 100 {
            c.round_rect(
                Rect::new(0, 0, WIDTH as i32, HEIGHT as i32),
                0,
                0,
                ((100 - u32::from(ui.desktop.brightness())) * 255 / 100) as u8,
            );
        }
    }
}
fn paint_wallpaper(
    c: &mut Canvas<'_>,
    wallpaper: &[u32],
    frost: Backdrop<'_>,
    style: composition::BackdropStyle,
) {
    let blur = if c.graphics_mode().minimal_motion() {
        0
    } else {
        (u32::from(style.blur) * 255 / 1024) as u8
    };
    c.wallpaper(wallpaper, frost, blur, style.alpha());
}
fn paint_pages(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &gen_shell::Shell,
    now: u64,
    frost: Backdrop<'_>,
) {
    paint_launcher_pages(c, ui, shell, now, frost);
}
/// Snapshot the covered route without Controls' translation or source fade.
/// This shares the actual page/window painters; it is never a preview renderer.
fn paint_controls_source(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &gen_shell::Shell,
    now: u64,
    frost: Backdrop<'_>,
) {
    if ui.has_desktop_windows() {
        views::desktop_windows::draw(c, ui, shell, now, frost, frost);
        return;
    }
    if composition::WindowBase::for_modal(ui.covered_modal()) == composition::WindowBase::Wallpaper
    {
        if ui.screen.index().is_some() {
            views::launcher_composition::draw_controls_source(c, ui, shell, now, frost);
        } else {
            views::page(c, ui.screen, ui, shell, now, frost);
        }
    }
    c.offset_x = 0;
    c.offset_y = 0;
    c.opacity = 255;
    views::covered_panel(c, ui, shell, now, frost);
}
fn paint_launcher_pages(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &gen_shell::Shell,
    now: u64,
    frost: Backdrop<'_>,
) {
    if views::navigation_pages(c, ui, shell, now, frost, false) {
        return;
    }
    if ui.screen.index().is_some() {
        views::launcher_composition(c, ui, shell, now, frost);
    } else {
        views::page(c, ui.screen, ui, shell, now, frost);
    }
    c.offset_x = 0;
    c.offset_y = 0;
    c.opacity = 255;
    views::covered_panel(c, ui, shell, now, frost);
}
