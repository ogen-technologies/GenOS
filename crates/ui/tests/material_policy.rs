//! Design-system regression checks: shared materials, real backdrops and cost.
use gen_app_contract::{AppId, scene::AppEvent};
use gen_builtin_apps::{Kind, Services, handle};
use gen_graphics::{Command, ImageId, MAX_COMMANDS, Primitive, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, Modal, Renderer, Screen, UiState, layout};
use std::{fs, path::Path};

struct Store;
impl Services for Store {
    fn read(&mut self, _: &mut [u8]) -> Result<usize, gen_app_contract::AppError> {
        Err(gen_app_contract::AppError::NotFound)
    }
    fn write(&mut self, _: &[u8]) -> Result<(), gen_app_contract::AppError> {
        Ok(())
    }
    fn resource(
        &mut self,
        _: gen_app_contract::Resource,
    ) -> Result<(), gen_app_contract::AppError> {
        Err(gen_app_contract::AppError::Unsupported)
    }
}
fn neutral(rgb: u32) -> bool {
    let channels = [(rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255];
    channels.iter().max().unwrap() - channels.iter().min().unwrap() <= 10
}
fn review(ui: &mut UiState, shell: &Shell) -> Vec<Command> {
    let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut frame, ui, shell, 1000, 4);
    let commands = frame
        .commands()
        .expect("materials must fit the existing GPU budget");
    for command in commands {
        let Command::Draw(d) = command else { continue };
        let screen_shade =
            d.top == 0 && d.bounds == layout::CANVAS && ui.modal() == Some(Modal::Controls);
        if d.primitive == Primitive::Glass {
            assert!(neutral(d.top), "optical tint must remain neutral: {d:?}");
            assert!(
                (0..=80).contains(&d.parameters[4]),
                "shared optical materials retain at least 68% transmission: {d:?}"
            );
            if d.image == ImageId::SCENE {
                assert_eq!(gen_graphics::glass::filtered_source(d), ImageId::MODAL);
                assert_eq!(
                    d.parameters[5] & 255,
                    255,
                    "composed text is transmitted only through its filtered source: {d:?}"
                );
            } else {
                assert!(
                    matches!(d.parameters[5] & 255, 24 | 96 | 160),
                    "public wallpaper keeps the shared role's optical recipe: {d:?}"
                );
            }
        }
        if d.primitive == Primitive::Image && d.parameters[1] > 0 && !screen_shade {
            assert!(
                neutral(d.top),
                "a shared glass surface must not inherit an app colour: {d:?}"
            );
            assert!(
                d.parameters[1] <= 180,
                "an opaque tint hides the filtered backdrop: {d:?}"
            );
        }
        let native = matches!(ui.modal(), Some(Modal::Application(_)));
        let system_page = matches!(
            ui.screen(),
            Screen::Settings
                | Screen::DeviceSettings
                | Screen::DeviceInfo
                | Screen::Privacy
                | Screen::Activity
        );
        let keyboard = gen_ui::keyboard::layout::PANEL;
        let opaque_app_surface = ((native || system_page) && d.bounds == layout::CANVAS)
            || (native
                && d.bounds == gen_ui::Rect::new(0, keyboard.y, 480, keyboard.h + 32).inset(1));
        let lens = [layout::CENTER, layout::SEARCH_INPUT]
            .iter()
            .any(|r| d.bounds.intersection(*r) == d.bounds);
        if d.primitive == Primitive::Rounded
            && d.bounds.w * d.bounds.h > 96 * 96
            && !lens
            && !screen_shade
        {
            assert!(
                d.alpha <= 180 || opaque_app_surface,
                "large flat fills are reserved for explicit screen treatments: {d:?}"
            );
            assert!(
                neutral(d.top) || d.alpha <= 32,
                "large surfaces can only have restrained state accents: {d:?}"
            );
        }
    }
    commands.to_vec()
}
#[test]
fn native_canvases_and_glass_overlays_keep_their_distinct_neutral_roles() {
    let shell = Shell::new();
    for kind in [
        Kind::Phone,
        Kind::Contacts,
        Kind::Messages,
        Kind::Notes,
        Kind::Camera,
        Kind::Atlas,
    ] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::Launch(kind.id()), 0);
        ui.show_application(kind.id(), handle(kind, AppEvent::Start, &mut Store), 0);
        review(&mut ui, &shell);
    }
    for screen in [
        Screen::Settings,
        Screen::DeviceSettings,
        Screen::DeviceInfo,
        Screen::Privacy,
        Screen::Activity,
    ] {
        let mut ui = UiState::new();
        ui.navigate(screen, 0);
        review(&mut ui, &shell);
    }
    for modal in [
        Modal::AppMenu(AppId::Notes),
        Modal::Preferences,
        Modal::Account,
        Modal::DataSharing,
        Modal::Controls,
    ] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.open(modal, 0);
        review(&mut ui, &shell);
    }
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(gen_ui::Screen::Applications, 0);
    ui.activate(Action::Orbit(gen_ui::OrbitAction::Add), 300);
    assert_eq!(ui.modal(), Some(Modal::OrbitEditor));
    review(&mut ui, &shell);
    ui.activate(Action::Orbit(gen_ui::OrbitAction::NewFolder), 1100);
    // Naming combines the same overlay material and shared keyboard.
    let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut frame, &mut ui, &shell, 1600, 4);
    assert_keyboard_material(frame.commands().unwrap(), ImageId::SCENE, ImageId::MODAL);
    let mut ui = UiState::new();
    ui.open_search(0);
    let commands = review(&mut ui, &shell);
    assert_keyboard_material(&commands, ImageId::WALLPAPER, ImageId::FROST);
}

#[test]
fn native_keyboard_keeps_the_neutral_canvas_on_cached_and_uncached_gpu_paths() {
    let shell = Shell::new();
    for mode in gen_system::graphics::Mode::ALL {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.open(Modal::Application(AppId::Notes), 0);
        ui.show_application(
            AppId::Notes,
            handle(Kind::Notes, AppEvent::Start, &mut Store),
            0,
        );
        ui.activate(Action::FocusApplication(1), 500);
        let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        for serial in 0..3 {
            let mut frame = SceneFrame::new(&mut arena, 1);
            let prepared = renderer
                .prepare(&mut frame, &mut ui, &shell, 1000 + serial * 16, 4)
                .unwrap();
            let panel = gen_ui::keyboard::layout::PANEL;
            let bounds = gen_ui::Rect::new(0, panel.y, 480, panel.h + 32);
            let commands = frame.commands().unwrap();
            assert!(commands.iter().any(|c| matches!(c, Command::Draw(d)
                if d.bounds == bounds && d.primitive == Primitive::Rounded && d.alpha == 255 && neutral(d.top))));
            assert!(!commands.iter().any(|c| matches!(c, Command::Draw(d)
                if d.bounds == bounds && matches!(d.primitive, Primitive::Image | Primitive::Glass))));
            prepared.commit(&mut renderer, &mut ui);
        }
        assert!(
            renderer.application_reuses > 0,
            "the retained path must be exercised"
        );
    }
}

fn assert_keyboard_material(commands: &[Command], sharp: ImageId, filtered: ImageId) {
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, Command::Draw(d)
        if d.primitive == Primitive::Glass
            && d.image == sharp
            && gen_graphics::glass::filtered_source(d) == filtered
            && d.bounds.y == gen_ui::keyboard::layout::PANEL.y
            && d.bounds.w == 480
            // The chosen clear default removes transmission tint; angular
            // optical reflection remains part of the independent rim shader.
            && d.parameters[4] == 0
            && d.top == 0x202226
            && d.parameters[5] & 255 == if sharp == ImageId::SCENE { 255 } else { 96 })),
        "the keyboard retains the common material and its authorized sharp/filtered pair"
    );
}

#[test]
fn settings_data_sharing_uses_filtered_transmission_in_every_profile_and_flat_fallback() {
    use gen_system::graphics::Mode;
    let shell = Shell::new();
    for mode in Mode::ALL {
        for contrast in [false, true] {
            for strength in [0, 85] {
                let mut ui = UiState::new();
                ui.sync_applications(&shell);
                ui.activate(Action::GraphicsMode(mode), 0);
                // Retain the historical optical recipe in this transmission
                // regression; screenshot defaults are tested separately.
                ui.activate(
                    Action::SettingsSlider(gen_ui::settings::Slider::Transparency, 78),
                    0,
                );
                ui.activate(
                    Action::SettingsSlider(gen_ui::settings::Slider::GlassBorder, 1),
                    0,
                );
                if contrast {
                    ui.activate(Action::Contrast, 0);
                }
                ui.activate(Action::Refraction(strength), 0);
                ui.navigate(Screen::Settings, 0);
                let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
                let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
                renderer.render(&mut SceneFrame::new(&mut arena, 1), &mut ui, &shell, 500, 4);
                ui.open(Modal::DataSharing, 600);
                let mut frame = SceneFrame::new(&mut arena, 1);
                renderer.render(&mut frame, &mut ui, &shell, 1000, 4);
                assert_eq!(ui.screen(), Screen::Settings);
                assert_eq!(ui.modal(), Some(Modal::DataSharing));
                let mut output = false;
                let mut found = false;
                for command in frame.commands().unwrap() {
                    match command {
                        Command::Begin { target, .. } => output = *target == ImageId::OUTPUT,
                        Command::Draw(d) if output && d.bounds == layout::PANEL.inset(1) => {
                            if contrast {
                                assert_eq!(d.primitive, Primitive::Rounded);
                                assert_eq!(d.alpha, 255);
                                found = true;
                            } else if mode == Mode::Maximum && strength != 0 {
                                assert_eq!(d.primitive, Primitive::Glass);
                                assert_eq!(d.image, ImageId::SCENE);
                                assert_eq!(gen_graphics::glass::filtered_source(d), ImageId::MODAL);
                                assert_eq!(d.parameters[5] & 255, 255);
                                assert_eq!(d.parameters[3], i32::from(strength));
                                assert_eq!(d.parameters[4], 63);
                                assert_eq!(d.top, 0x3b3d40);
                                found = true;
                            } else if d.primitive == Primitive::Image {
                                assert_eq!(d.image, ImageId::MODAL);
                                found = true;
                            }
                        }
                        Command::Draw(d) if output && d.primitive == Primitive::Glass => {
                            assert_ne!(gen_graphics::glass::filtered_source(d), ImageId::SCENE);
                        }
                        _ => {}
                    }
                }
                assert!(
                    found,
                    "profile={mode:?} contrast={contrast} refraction={strength}"
                );
                if mode == Mode::Low {
                    assert!(frame.commands().unwrap().iter().any(|c| matches!(
                        c,
                        Command::Blur {
                            source: ImageId::WALLPAPER,
                            target: ImageId::MODAL,
                            radius: 0,
                            ..
                        }
                    )));
                }
            }
        }
    }
}
#[test]
fn software_menu_blurs_the_scene_once_and_never_during_its_animation() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Applications, 0);
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 500);
    let before = renderer.stats().backdrop_blurs;
    ui.open(Modal::AppMenu(AppId::Notes), 1000);
    for now in [1000, 1040, 1100, 1180, 2000] {
        renderer.render(&mut pixels, &mut ui, &shell, now);
        assert_eq!(renderer.stats().backdrop_blurs, before + 1);
    }
    ui.close(2100);
    renderer.render(&mut pixels, &mut ui, &shell, 2400);
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(renderer.stats().backdrop_blurs, before + 1);
}
#[test]
fn low_sheets_sample_the_prepared_public_surface_not_private_scene_pixels() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::GraphicsMode(gen_system::graphics::Mode::Low), 0);
    ui.navigate(Screen::Applications, 0);
    ui.open(Modal::AppMenu(AppId::Notes), 10);
    let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut frame, &mut ui, &shell, 1000, 4);
    let commands = frame.commands().unwrap();
    assert!(commands.iter().any(|c| matches!(
        c,
        Command::Blur {
            source: ImageId::WALLPAPER,
            target: ImageId::MODAL,
            radius: 0,
            ..
        }
    )));
    let mut output = false;
    let mut panels = 0;
    for command in commands {
        match command {
            Command::Begin { target, .. } => output = *target == ImageId::OUTPUT,
            Command::Draw(draw) if output && draw.primitive == Primitive::Image => {
                if draw.image == ImageId::SCENE {
                    assert_eq!(
                        draw.bounds,
                        layout::CANVAS,
                        "only the page surrounding a sheet may copy the private scene"
                    );
                    assert_eq!(
                        draw.parameters[1], 0,
                        "the sheet must use the prepared public backdrop"
                    );
                }
                if draw.image == ImageId::MODAL && draw.bounds != layout::CANVAS {
                    panels += 1;
                }
            }
            _ => {}
        }
    }
    assert!(
        panels > 0,
        "the sheet must actually sample its public source"
    );
}

#[test]
fn views_cannot_define_their_own_rgb_backgrounds_or_bypass_material_roles() {
    fn check(path: &Path) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                check(&entry.unwrap().path());
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            let source = fs::read_to_string(path).unwrap();
            assert!(
                !source.contains(".glass("),
                "{}: choose a Material role; raw tint/opacity bypasses the design system",
                path.display()
            );
            for suffix in source.split("0x").skip(1) {
                let hex: String = suffix.chars().take_while(char::is_ascii_hexdigit).collect();
                if hex.len() == 6 || hex.len() == 8 {
                    // The central lens has an explicitly approved identity.
                    let lens = path.ends_with("views/lens.rs")
                        && ["020610", "35545e", "19243b"].contains(&hex.as_str());
                    assert!(
                        lens,
                        "{}: raw RGB {hex}; add a reviewed semantic token/material instead",
                        path.display()
                    );
                }
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in ["views", "components.rs", "security_views.rs"] {
        check(&root.join(file));
    }
}
