//! The same views as the software renderer, recorded as bounded drawing commands.
//! Modal textures are rebuilt only when their source/security revision changes.
use crate::*;
use gen_graphics::{Command, ImageId, SceneFrame};

fn record_private_retirement(frame: &mut SceneFrame<'_>) {
    for target in [ImageId::SCENE, ImageId::MODAL, ImageId::BLUR_SCRATCH] {
        frame.push(Command::Begin { target, clear: 0 });
    }
    for i in 0..task_surfaces::SLOTS {
        frame.push(Command::Begin {
            target: task_surfaces::image(i),
            clear: 0,
        });
    }
}
/// Public-only ordered cover. It reads neither Shell nor UI state and retires
/// the same private layers as the normal lock path before clearing scanout.
pub fn record_security_cover(frame: &mut SceneFrame<'_>) {
    record_private_retirement(frame);
    frame.push(Command::Begin {
        target: ImageId::OUTPUT,
        clear: 0,
    });
}

/// Exclusive SCENE ownership while a settled native application is visible.
/// All painters of SCENE retire this owner before recording their own source.
#[derive(Clone, Copy, Eq, PartialEq)]
struct ApplicationSource {
    backdrop: BackdropKey,
    app: gen_app_contract::AppId,
    focus: Option<u16>,
    cursor: usize,
    caret: bool,
    pressed: Option<u16>,
    offset: i32,
    bottom: i32,
}
impl ApplicationSource {
    fn new(ui: &UiState, key: BackdropKey, now: u64) -> Option<Self> {
        let Some(Modal::Application(app)) = ui.modal else {
            return None;
        };
        if ui.window_mode() == gen_desktop::windows::Mode::Windowed
            || ui.session_covered()
            || ui.window_compositing()
            || ui.native_routes.presented()
            || ui.animating(now)
            || ui.closing
        {
            return None;
        }
        let scene = ui.app_scene.as_ref()?;
        Some(Self {
            backdrop: key,
            app,
            focus: ui.app_input_focus,
            cursor: ui.app_input.cursor(),
            caret: ui.app_input_focus.is_some() && ui.keyboard.caret_visible(now),
            pressed: ui
                .scene_nodes(app, scene)
                .find(|n| {
                    ui.pressed(Action::AppEvent(
                        app,
                        gen_app_contract::scene::AppEvent::Activate(n.id),
                    ))
                })
                .map(|n| n.id),
            offset: ui.application_offset(now),
            bottom: ui.application_bottom(now),
        })
    }
}

#[derive(Clone, Default)]
pub struct SceneRenderer {
    palette: Option<gen_desktop::appearance::Palette>,
    snapshot: Option<BackdropKey>,
    task_reset: bool,
    menu_source: bool,
    lock_surface: bool,
    window_snapshot: Option<BackdropKey>,
    application_source: Option<ApplicationSource>,
    application_candidate: Option<ApplicationSource>,
    pub application_builds: u64,
    pub application_reuses: u64,
    routes: Option<(BackdropKey, navigation::Route, navigation::Route)>,
    route_layers: bool,
    divisor: u8,
    graphics: gen_system::graphics::Mode,
    pub frames: u64,
    pub blurs: u64,
}
/// One speculative recording. Owns metadata only, never pixels or borrowed UI.
/// Commit only after atomic backend submission; dropping it rolls back caches.
pub struct PreparedScene {
    next: SceneRenderer,
    backdrop_class: BackdropClass,
    revision: Option<u64>,
    policy: u64,
    publications: u64,
    epoch: u64,
    divisor: u8,
    pub recorded_at: u64,
    pub commands: usize,
    pub work: gen_graphics::telemetry::CommandWork,
}
impl PreparedScene {
    pub fn current(&self, ui: &UiState, shell: &gen_shell::Shell, epoch: u64, divisor: u8) -> bool {
        self.revision.is_some()
            && self.backdrop_class == composition::material_backdrop_class(ui)
            && self.revision == ui.composition_revision()
            && self.policy == shell.policy().audit().newest(0).map_or(0, |e| e.sequence)
            && self.publications == shell.publication_revision()
            && self.epoch == epoch
            && self.divisor == divisor
    }
    pub fn commit(self, renderer: &mut SceneRenderer, ui: &mut UiState) {
        *renderer = self.next;
        SceneRenderer::submitted(ui, self.recorded_at);
    }
}
impl SceneRenderer {
    pub fn prepare(
        &self,
        frame: &mut SceneFrame<'_>,
        ui: &mut UiState,
        shell: &gen_shell::Shell,
        now: u64,
        divisor: u8,
    ) -> Result<PreparedScene, gen_graphics::GraphicsError> {
        let mut next = self.clone();
        next.render(frame, ui, shell, now, divisor);
        let work = gen_graphics::telemetry::CommandWork::measure(frame.commands()?);
        Ok(PreparedScene {
            next,
            backdrop_class: composition::material_backdrop_class(ui),
            revision: ui.composition_revision(),
            policy: shell.policy().audit().newest(0).map_or(0, |e| e.sequence),
            publications: shell.publication_revision(),
            epoch: frame.epoch,
            divisor,
            recorded_at: now,
            commands: work.commands,
            work,
        })
    }

    pub fn submitted(ui: &mut UiState, now: u64) {
        ui.presented(now);
    }
    /// Full resource loss, profile replacement or security epoch transition.
    pub fn invalidate(&mut self) {
        self.invalidate_private();
        self.divisor = 0;
    }
    /// Public wallpaper/frost remain valid across an ordinary public cover.
    /// Private surfaces must still be cleared by the ordered frame commands.
    fn invalidate_private(&mut self) {
        self.snapshot = None;
        self.window_snapshot = None;
        self.application_source = None;
        self.application_candidate = None;
        self.task_reset = true;
        self.routes = None;
    }
    pub fn render(
        &mut self,
        frame: &mut SceneFrame<'_>,
        ui: &mut UiState,
        shell: &gen_shell::Shell,
        now: u64,
        divisor: u8,
    ) {
        ui.sync_applications(shell);
        ui.advance(now);
        let mode = ui.graphics_mode();
        let palette = ui.desktop.appearance().wallpaper;
        if self.palette != Some(palette) {
            // Public source replacement needs one new FROST. Dependent scene
            // keys already include the full palette; leave unrelated private
            // owners to their normal retirement and security erasure paths.
            self.divisor = 0;
            self.palette = Some(palette);
        }
        if self.graphics != mode {
            self.invalidate();
            self.graphics = mode;
        }
        let divisor = divisor.max(match mode {
            gen_system::graphics::Mode::Maximum => 4,
            gen_system::graphics::Mode::Balanced => 8,
            gen_system::graphics::Mode::Low => 16,
        });
        if ui.session_covered() && !self.lock_surface {
            self.invalidate_private();
            self.menu_source = false;
            self.route_layers = false;
            record_private_retirement(frame);
            self.task_reset = false;
            self.lock_surface = true;
        }
        if !ui.session_covered() {
            self.lock_surface = false;
        }
        let key = BackdropKey::new(ui, shell, now);
        let application_source = ApplicationSource::new(ui, key, now);
        if application_source.is_none() {
            self.application_candidate = None;
        }
        if self.application_source.is_some() && application_source.is_none() {
            frame.push(Command::Begin {
                target: ImageId::SCENE,
                clear: 0,
            });
            self.application_source = None;
        }
        let app_menu = matches!(ui.modal, Some(Modal::AppMenu(_) | Modal::OrbitEditor));
        let private_controls = composition::private_controls(ui);
        if self.menu_source
            && !private_controls
            && matches!(
                ui.modal,
                None | Some(Modal::Controls | Modal::Communication | Modal::Application(_))
            )
        {
            for target in [ImageId::SCENE, ImageId::MODAL] {
                frame.push(Command::Begin { target, clear: 0 });
            }
            self.menu_source = false;
            self.snapshot = None;
            self.window_snapshot = None;
        }
        if self.task_reset {
            for i in 0..task_surfaces::SLOTS {
                frame.push(Command::Begin {
                    target: task_surfaces::image(i),
                    clear: 0,
                });
            }
            self.task_reset = false;
        }
        if self.divisor != divisor && !ui.screen_off() {
            frame.push(Command::Blur {
                source: ImageId::WALLPAPER,
                target: ImageId::FROST,
                radius: mode.blur_radius(16),
                divisor,
            });
            self.divisor = divisor;
            self.snapshot = None;
            self.blurs += 1;
            self.routes = None;
        }
        if ui.session_covered() {
            frame.push(Command::Begin {
                target: ImageId::OUTPUT,
                clear: 0,
            });
            if !ui.screen_off() {
                let mut c = Canvas::recording(frame, WIDTH, HEIGHT)
                    .expect("logical display")
                    .with_graphics_mode(ui.graphics_mode())
                    .with_material_backdrop(MaterialBackdrop::new(
                        Backdrop::Texture(ImageId::WALLPAPER),
                        Backdrop::Texture(ImageId::FROST),
                    ))
                    .with_material_options(
                        ui.desktop.glass_refraction(),
                        ui.animating(now) || ui.interacting(),
                    )
                    .with_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
                wallpaper(&mut c, composition::BackdropStyle::default());
                views::lock_screen(&mut c, ui, now, Backdrop::Texture(ImageId::FROST));
                if !ui.native_brightness && ui.desktop.brightness() < 100 {
                    c.round_rect(
                        layout::CANVAS,
                        0,
                        0,
                        ((100 - u32::from(ui.desktop.brightness())) * 255 / 100) as u8,
                    );
                }
            }
            self.frames = self.frames.saturating_add(1);
            return;
        }
        if ui.desktop_composition() {
            self.snapshot = None;
            self.window_snapshot = None;
            self.application_source = None;
            self.application_candidate = None;
            frame.push(Command::Begin {
                target: ImageId::OUTPUT,
                clear: 0,
            });
            let mut c = Canvas::recording(frame, WIDTH, HEIGHT)
                .expect("logical desktop")
                .with_graphics_mode(mode)
                .with_material_backdrop(MaterialBackdrop::new(
                    Backdrop::Texture(ImageId::WALLPAPER),
                    Backdrop::Texture(ImageId::FROST),
                ))
                .with_material_options(
                    ui.desktop.glass_refraction(),
                    ui.animating(now) || ui.interacting(),
                )
                .with_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
            views::desktop_windows::draw(
                &mut c,
                ui,
                shell,
                now,
                Backdrop::Texture(ImageId::WALLPAPER),
                Backdrop::Texture(ImageId::FROST),
            );
            views::chrome(&mut c, ui, shell, now, Backdrop::Texture(ImageId::FROST));
            views::lock_handoff(
                &mut c,
                ui,
                now,
                Backdrop::Texture(ImageId::WALLPAPER),
                Backdrop::Texture(ImageId::FROST),
            );
            if !ui.native_brightness && ui.desktop.brightness() < 100 {
                c.round_rect(
                    layout::CANVAS,
                    0,
                    0,
                    ((100 - u32::from(ui.desktop.brightness())) * 255 / 100) as u8,
                );
            }
            self.frames = self.frames.saturating_add(1);
            return;
        }
        let route_motion = ui.navigation_motion(now);
        if route_motion.is_none() && self.route_layers {
            self.routes = None;
            self.route_layers = false;
            // Route layers reuse two launcher surfaces. Erase them before their
            // next owner, including lock, revocation and interrupted navigation.
            for target in [ImageId(9), ImageId(10)] {
                frame.push(Command::Begin { target, clear: 0 });
            }
        }
        // One retained native source; open tasks are lightweight launcher icons.
        if ui.window_compositing() && ui.modal != Some(Modal::Controls) {
            let presentation = ui.window_presentation(now);
            if presentation.content_alpha > 0 && self.window_snapshot != Some(key) {
                frame.push(Command::Begin {
                    target: ImageId::SCENE,
                    clear: theme::DEEP | 0xff000000,
                });
                let mut c = Canvas::recording(frame, WIDTH, HEIGHT)
                    .expect("logical display")
                    .with_graphics_mode(ui.graphics_mode())
                    .with_material_backdrop(MaterialBackdrop::new(
                        Backdrop::Texture(ImageId::WALLPAPER),
                        Backdrop::Texture(ImageId::FROST),
                    ))
                    .with_material_options(
                        ui.desktop.glass_refraction(),
                        ui.animating(now) || ui.interacting(),
                    )
                    .with_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
                if composition::WindowBase::for_modal(ui.modal)
                    == composition::WindowBase::Wallpaper
                {
                    c.copy(Backdrop::Texture(ImageId::WALLPAPER));
                }
                views::window(&mut c, ui, shell, now, Backdrop::Texture(ImageId::FROST));
                self.window_snapshot = Some(key);
            }
            frame.push(Command::Begin {
                target: ImageId::OUTPUT,
                clear: 0,
            });
            let mut c = Canvas::recording(frame, WIDTH, HEIGHT)
                .expect("logical display")
                .with_graphics_mode(ui.graphics_mode())
                .with_material_backdrop(MaterialBackdrop::new(
                    Backdrop::Texture(ImageId::WALLPAPER),
                    Backdrop::Texture(ImageId::FROST),
                ))
                .with_material_options(
                    ui.desktop.glass_refraction(),
                    ui.animating(now) || ui.interacting(),
                )
                .with_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
            let destination = ui.launcher_return().destination;
            let style = composition::BackdropStyle::page(
                ui.window_background().index().unwrap_or(1) * 1024,
            )
            .communication(if destination.modal == Some(Modal::Communication) {
                1024
            } else {
                0
            });
            wallpaper(&mut c, style);
            views::window_background(&mut c, ui, shell, now, Backdrop::Texture(ImageId::FROST));
            if presentation.content_alpha > 0 {
                c.opacity = presentation.content_alpha;
                views::window_shadow(&mut c, ui, now, presentation.bounds, presentation.radius);
                c.surface(
                    presentation.bounds,
                    Backdrop::Texture(ImageId::SCENE),
                    layout::tasks::WINDOW,
                    presentation.radius,
                );
                c.opacity = 255;
            }
            views::icon_transition(&mut c, ui, presentation);
            self.snapshot = None;
            views::chrome(&mut c, ui, shell, now, Backdrop::Texture(ImageId::FROST));
            views::lock_handoff(
                &mut c,
                ui,
                now,
                Backdrop::Texture(ImageId::WALLPAPER),
                Backdrop::Texture(ImageId::FROST),
            );
            if !ui.native_brightness && ui.desktop.brightness() < 100 {
                c.round_rect(
                    layout::CANVAS,
                    0,
                    0,
                    ((100 - u32::from(ui.desktop.brightness())) * 255 / 100) as u8,
                );
            }
            self.frames = self.frames.saturating_add(1);
            return;
        }
        if self.window_snapshot.take().is_some() {
            frame.push(Command::Begin {
                target: ImageId::SCENE,
                clear: 0,
            });
        }
        if let Some(motion) = route_motion {
            let stamp = (key, motion.from, motion.to);
            if self.routes != Some(stamp) {
                for (index, route) in [motion.from, motion.to].into_iter().enumerate() {
                    frame.push(Command::Begin {
                        target: ImageId(9 + index as u16),
                        clear: 0,
                    });
                    let mut c = Canvas::recording(frame, WIDTH, HEIGHT)
                        .expect("logical display")
                        .with_graphics_mode(ui.graphics_mode())
                        .with_material_backdrop(MaterialBackdrop::new(
                            Backdrop::Texture(ImageId::WALLPAPER),
                            Backdrop::Texture(ImageId::FROST),
                        ))
                        .with_material_options(
                            ui.desktop.glass_refraction(),
                            ui.animating(now) || ui.interacting(),
                        )
                        .with_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
                    c.set_clip(Rect::new(
                        0,
                        layout::HEADER_HEIGHT,
                        WIDTH as i32,
                        HEIGHT as i32 - layout::HEADER_HEIGHT,
                    ));
                    views::page_at(
                        &mut c,
                        route,
                        ui,
                        shell,
                        now,
                        Backdrop::Texture(ImageId::FROST),
                    );
                }
                self.routes = Some(stamp);
                self.route_layers = true;
            }
        }
        let controls = ui.modal == Some(Modal::Controls);
        let communication = ui.modal == Some(Modal::Communication);
        let application = matches!(ui.modal, Some(Modal::Application(_)));
        let needs_base =
            composition::WindowBase::for_modal(ui.modal) == composition::WindowBase::Wallpaper;
        let style = composition::BackdropStyle::page(ui.page_position(now))
            .communication(if communication { ui.progress(now) } else { 0 })
            .controls(if controls { ui.progress(now) } else { 0 });
        if ui.modal.is_some()
            && (!controls || private_controls)
            && !communication
            && !application
            && self.snapshot != Some(key)
        {
            frame.push(Command::Begin {
                target: ImageId::SCENE,
                clear: 0,
            });
            let mut c = Canvas::recording(frame, WIDTH, HEIGHT)
                .expect("bounded logical display")
                .with_graphics_mode(ui.graphics_mode())
                .with_material_backdrop(MaterialBackdrop::new(
                    Backdrop::Texture(ImageId::WALLPAPER),
                    Backdrop::Texture(ImageId::FROST),
                ))
                .with_material_options(
                    ui.desktop.glass_refraction(),
                    ui.animating(now) || ui.interacting(),
                )
                .with_visual(ui.source_visual(), ui.wallpaper_offset(now));
            if private_controls {
                if composition::WindowBase::for_modal(ui.covered_modal())
                    == composition::WindowBase::Wallpaper
                {
                    wallpaper(&mut c, composition::controls_source_style(ui));
                }
                paint_controls_source(&mut c, ui, shell, now, Backdrop::Texture(ImageId::FROST));
            } else {
                wallpaper(&mut c, style);
                paint_pages(&mut c, ui, shell, now, Backdrop::Texture(ImageId::FROST));
            }
            frame.push(Command::Blur {
                source: if mode.minimal_motion() || (private_controls && ui.high_contrast) {
                    ImageId::WALLPAPER
                } else {
                    ImageId::SCENE
                },
                target: ImageId::MODAL,
                radius: if ui.high_contrast || mode.minimal_motion() {
                    0
                } else {
                    mode.blur_radius(16)
                },
                divisor,
            });
            self.blurs += 1;
            self.menu_source = true;
            self.snapshot = Some(key);
        }
        if let Some(source) = application_source {
            if self.application_source == Some(source) {
                self.application_reuses = self.application_reuses.saturating_add(1);
            } else if self.application_candidate == Some(source) {
                // Admit after two matching presentations. Continuously changing
                // content keeps the direct path, without an extra full-size copy.
                frame.push(Command::Begin {
                    target: ImageId::SCENE,
                    clear: 0,
                });
                let mut c = Canvas::recording(frame, WIDTH, HEIGHT)
                    .expect("bounded application surface")
                    .with_graphics_mode(ui.graphics_mode())
                    .with_material_backdrop(MaterialBackdrop::new(
                        Backdrop::Texture(ImageId::WALLPAPER),
                        Backdrop::Texture(ImageId::FROST),
                    ))
                    .with_material_options(
                        ui.desktop.glass_refraction(),
                        ui.animating(now) || ui.interacting(),
                    )
                    .with_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
                views::application::window_scene(
                    &mut c,
                    ui,
                    source.app,
                    ui.app_scene.as_ref(),
                    now,
                    true,
                );
                self.application_source = Some(source);
                self.application_builds = self.application_builds.saturating_add(1);
            }
        }
        self.application_candidate = application_source;
        frame.push(Command::Begin {
            target: ImageId::OUTPUT,
            clear: 0,
        });
        let mut c = Canvas::recording(frame, WIDTH, HEIGHT)
            .expect("bounded logical display")
            .with_graphics_mode(ui.graphics_mode())
            .with_material_backdrop(MaterialBackdrop::new(
                Backdrop::Texture(ImageId::WALLPAPER),
                Backdrop::Texture(ImageId::FROST),
            ))
            .with_material_options(
                ui.desktop.glass_refraction(),
                ui.animating(now) || ui.interacting(),
            )
            .with_visual(ui.desktop.appearance(), ui.wallpaper_offset(now));
        if needs_base
            && !private_controls
            && (ui.modal.is_none() || controls || communication || application)
        {
            wallpaper(&mut c, style);
            composite_pages(&mut c, ui, shell, now, Backdrop::Texture(ImageId::FROST));
        }
        if application {
            if application_source.is_some() && self.application_source == application_source {
                c.copy(Backdrop::Texture(ImageId::SCENE));
                views::keyboard::on_surface(&mut c, ui, now, None);
            } else {
                views::modal(&mut c, ui, shell, now, Backdrop::Texture(ImageId::FROST));
            }
            self.snapshot = None;
        } else if app_menu {
            c.set_material_backdrop(Some(composition::sheet_backdrop(
                ui,
                MaterialBackdrop::new(
                    Backdrop::Texture(ImageId::SCENE),
                    Backdrop::Texture(ImageId::MODAL),
                ),
            )));
            c.copy(Backdrop::Texture(ImageId::SCENE));
            c.round_rect(layout::CANVAS, 0, 0, (ui.progress(now) * 66 / 1024) as u8);
            views::modal(&mut c, ui, shell, now, Backdrop::Texture(ImageId::MODAL));
        } else if controls {
            if private_controls {
                let pair = MaterialBackdrop::new(
                    Backdrop::Texture(ImageId::SCENE),
                    Backdrop::Texture(ImageId::MODAL),
                );
                c.set_material_backdrop(Some(composition::sheet_backdrop(ui, pair)));
                composition::controls_backdrop(&mut c, pair, ui.progress(now));
                views::modal(&mut c, ui, shell, now, pair.filtered);
            } else {
                views::modal(&mut c, ui, shell, now, Backdrop::Texture(ImageId::FROST));
            }
        } else if ui.modal.is_some() && !communication {
            c.set_material_backdrop(Some(composition::sheet_backdrop(
                ui,
                MaterialBackdrop::new(
                    Backdrop::Texture(ImageId::SCENE),
                    Backdrop::Texture(ImageId::MODAL),
                ),
            )));
            let progress = ui.progress(now);
            c.copy(Backdrop::Texture(ImageId::MODAL));
            c.round_rect(
                Rect::new(0, 0, WIDTH as i32, HEIGHT as i32),
                0,
                theme::DEEP,
                (progress * 116 / 1024) as u8,
            );
            c.offset_y = ((1024 - progress)
                * if ui.modal == Some(Modal::Communication) {
                    (HEIGHT as i32 - layout::HEADER_HEIGHT) as u32
                } else {
                    64
                }
                / 1024) as i32;
            c.opacity = (progress * 255 / 1024) as u8;
            views::modal(&mut c, ui, shell, now, Backdrop::Texture(ImageId::MODAL));
        } else {
            self.snapshot = None;
        }
        if !private_controls {
            c.set_material_backdrop(Some(MaterialBackdrop::new(
                Backdrop::Texture(ImageId::WALLPAPER),
                Backdrop::Texture(ImageId::FROST),
            )));
        }
        c.offset_x = 0;
        c.offset_y = 0;
        c.opacity = 255;
        views::inline_keyboard(&mut c, ui, now, Backdrop::Texture(ImageId::FROST));
        views::chrome(
            &mut c,
            ui,
            shell,
            now,
            Backdrop::Texture(if private_controls {
                ImageId::MODAL
            } else {
                ImageId::FROST
            }),
        );
        views::lock_handoff(
            &mut c,
            ui,
            now,
            Backdrop::Texture(ImageId::WALLPAPER),
            Backdrop::Texture(ImageId::FROST),
        );
        if !ui.native_brightness && ui.desktop.brightness() < 100 {
            c.round_rect(
                Rect::new(0, 0, WIDTH as i32, HEIGHT as i32),
                0,
                0,
                ((100 - u32::from(ui.desktop.brightness())) * 255 / 100) as u8,
            );
        }
        self.frames = self.frames.saturating_add(1);
    }
}
fn wallpaper(c: &mut Canvas<'_>, style: composition::BackdropStyle) {
    c.wallpaper_texture((u32::from(style.blur) * 255 / 1024) as u8, style.alpha());
}

fn composite_pages(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &gen_shell::Shell,
    now: u64,
    frost: Backdrop<'_>,
) {
    if !views::navigation_pages(c, ui, shell, now, frost, true) {
        paint_pages(c, ui, shell, now, frost);
    }
}
