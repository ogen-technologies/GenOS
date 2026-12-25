use gen_desktop::{
    Handedness,
    appearance::{ColorTarget as C, Rgb, Theme, Visual},
};
use gen_graphics::{Command, ImageId, Primitive, SceneFrame};
use gen_shell::Shell;
use gen_system::graphics::Mode;
use gen_ui::{
    Action, Modal, Phase, Renderer, Screen, UiState, layout,
    settings::{SettingsPage as Page, Slider},
};

fn tick(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut arena = vec![Command::EMPTY; gen_graphics::MAX_COMMANDS];
    gen_ui::gpu_scene::SceneRenderer::default().render(
        &mut SceneFrame::new(&mut arena, now),
        ui,
        shell,
        now,
        4,
    );
}

fn tap(ui: &mut UiState, shell: &Shell, key: &str, now: u64) {
    let area = ui.settings_viewport(now);
    for i in 0..32 {
        let r = ui.settings_entry_target(key, now).unwrap();
        if r.y >= area.y && r.y + r.h <= area.y + area.h {
            let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
            assert!(layout::hit_at(ui, shell, x, y, now).is_some(), "{key}");
            ui.pointer(x, y, Phase::Down, shell, now);
            ui.pointer(x, y, Phase::Up, shell, now + 20);
            return;
        }
        ui.key(
            if r.y < area.y {
                gen_hal::KeyCode::Up
            } else {
                gen_hal::KeyCode::Down
            },
            now + i,
        );
    }
    panic!("{key} never became visible")
}

#[test]
fn native_routes_presets_colour_editor_and_rgb_drag_share_their_painted_geometry() {
    for hand in Handedness::ALL {
        let shell = Shell::new();
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::ReducedMotion, 0);
        ui.activate(Action::Handedness(hand), 0);
        ui.navigate(Page::Display.screen(), 100);
        tap(&mut ui, &shell, "wallpaper", 120);
        assert_eq!(ui.screen(), Page::Wallpaper.screen());
        tap(&mut ui, &shell, "theme.ocean", 180);
        assert!(Theme::Ocean.selected(ui.desktop().appearance()));
        tap(&mut ui, &shell, "wallpaper.orb1", 240);
        assert_eq!(ui.screen(), Page::Color.screen());
        let slider = ui.settings_slider(Slider::Red, 300).unwrap();
        assert_eq!((slider.min, slider.max), (0, 255));
        let y = slider.track.y;
        ui.pointer(slider.x(35), y, Phase::Down, &shell, 300);
        ui.pointer(slider.x(255), y + 30, Phase::Move, &shell, 320);
        ui.pointer(slider.x(255), y + 30, Phase::Up, &shell, 340);
        assert_eq!(ui.desktop().appearance().color(C::OrbOne).channel(0), 255);
        assert_eq!(ui.desktop().appearance().glass.refraction(), 90);
        ui.activate(Action::Close, 380);
        assert_eq!(ui.screen(), Page::Wallpaper.screen());
        ui.navigate(Page::Glass.screen(), 400);
        for (kind, value) in [(Slider::Transparency, 100), (Slider::GlassBorder, 4)] {
            let key = kind.key();
            // Reveal the row by the ordinary list keyboard commands.
            let area = ui.settings_viewport(420);
            for i in 0..24 {
                let r = ui.settings_entry_target(key, 420).unwrap();
                if r.y >= area.y && r.y + r.h <= area.y + area.h {
                    break;
                }
                ui.key(gen_hal::KeyCode::Down, 420 + i);
            }
            let s = ui.settings_slider(kind, 460).unwrap();
            let start = ui.desktop().appearance().glass.transparency();
            let from = if kind == Slider::Transparency {
                s.x(start)
            } else {
                s.track.x
            };
            ui.pointer(from, s.track.y, Phase::Down, &shell, 460);
            ui.pointer(s.x(value), s.track.y, Phase::Move, &shell, 470);
            ui.pointer(s.x(value), s.track.y, Phase::Up, &shell, 480);
        }
        let glass = ui.desktop().appearance().glass;
        assert_eq!(glass.transparency(), 100);
        assert_eq!(glass.border(), 4);
        tap(&mut ui, &shell, "glass.tint", 520);
        assert_eq!(ui.screen(), Page::Color.screen());
        ui.activate(Action::SettingsSlider(Slider::Blue, 255), 540);
        assert_eq!(
            ui.desktop().appearance().glass.tint().unwrap().channel(2),
            255
        );
        assert_eq!(ui.desktop().appearance().color(C::OrbOne).channel(0), 255);
    }
}

#[test]
fn search_opens_the_named_colour_owner_without_mutating_it_or_finding_generic_channels() {
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Settings, 100);
    let before = ui.desktop().appearance();
    ui.activate(Action::SettingsFocus, 120);
    for (i, c) in "Orbe 2".chars().enumerate() {
        ui.key(gen_hal::KeyCode::Character(c), 130 + i as u64);
    }
    assert_eq!(ui.settings_result_count(), 1);
    ui.activate(Action::SettingsResult(0), 200);
    assert_eq!(ui.screen(), Page::Color.screen());
    assert_eq!(ui.desktop().appearance(), before);
    ui.activate(Action::SettingsSlider(Slider::Green, 123), 220);
    assert_eq!(ui.desktop().appearance().color(C::OrbTwo).channel(1), 123);
    assert_eq!(
        ui.desktop().appearance().color(C::OrbOne),
        before.color(C::OrbOne)
    );
}

#[test]
fn a_vertical_swipe_starting_on_a_slider_scrolls_the_page_without_changing_the_value() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Page::Glass.screen(), 100);
    let slider = ui.settings_slider(Slider::Transparency, 120).unwrap();
    let before = ui.desktop().appearance();
    let x = slider.x(50);
    let y = slider.track.y;
    ui.pointer(x, y, Phase::Down, &shell, 120);
    ui.pointer(x + 2, y - 150, Phase::Move, &shell, 160);
    ui.pointer(x + 2, y - 160, Phase::Up, &shell, 180);
    assert!(ui.list_scroll_offset() > 0);
    assert_eq!(ui.desktop().appearance(), before);
}

#[test]
fn rgb_thumb_taps_and_off_centre_grabs_preserve_the_value_until_the_finger_moves() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.activate(Action::AppearanceColor(C::OrbTwo), 100);
    ui.activate(Action::SettingsSlider(Slider::Red, 127), 120);
    let s = ui.settings_slider(Slider::Red, 140).unwrap();
    for (dx, drift) in [(-9, 6), (0, 6), (9, 12), (20, 6)] {
        let before = ui.desktop().appearance();
        let (x, y) = (s.x(127) + dx, s.track.y);
        ui.pointer(x, y, Phase::Down, &shell, 160);
        ui.pointer(x + drift, y, Phase::Up, &shell, 180);
        assert_eq!(ui.desktop().appearance(), before, "thumb grab at {dx}");
    }
    let x = s.x(127) + 9;
    ui.pointer(x, s.track.y, Phase::Down, &shell, 200);
    ui.pointer(x + 24, s.track.y + 1, Phase::Move, &shell, 220);
    ui.pointer(x + 24, s.track.y + 1, Phase::Up, &shell, 240);
    assert_eq!(
        ui.desktop().appearance().color(C::OrbTwo).channel(0),
        s.value(s.x(127) + 24),
        "a drag is relative to the grabbed thumb, without the initial 9px jump"
    );
    let x = s.x(220);
    ui.pointer(x, s.track.y, Phase::Down, &shell, 260);
    ui.pointer(x + 6, s.track.y + 2, Phase::Up, &shell, 280);
    assert_eq!(
        ui.desktop().appearance().color(C::OrbTwo).channel(0),
        220,
        "a small release drift must not discard a track tap or change its chosen value"
    );
}

#[test]
fn colour_owner_survives_private_revocation_and_retargeting_cancels_an_old_rgb_capture() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Settings, 20);
    ui.activate(Action::SettingsFocus, 40);
    ui.key(gen_hal::KeyCode::Character('x'), 60);
    assert_eq!(ui.settings_query(), "x");
    for (index, target) in C::WALLPAPER.into_iter().enumerate() {
        let now = 100 + index as u64 * 100;
        ui.activate(Action::AppearanceColor(target), now);
        let before = ui.desktop().appearance();
        ui.revoke_private_content(now + 20);
        assert_eq!(ui.screen(), Page::Color.screen());
        assert!(ui.settings_query().is_empty());
        ui.activate(Action::SettingsSlider(Slider::Blue, 201), now + 40);
        assert_eq!(
            ui.desktop().appearance(),
            before.with_color(target, before.color(target).with_channel(2, 201)),
            "a public route must keep its owner while private payloads are cleared"
        );
    }
    ui.activate(Action::AppearanceColor(C::OrbOne), 1000);
    let s = ui.settings_slider(Slider::Red, 1020).unwrap();
    let x = s.x(ui.desktop().appearance().color(C::OrbOne).channel(0));
    ui.pointer(x, s.track.y, Phase::Down, &shell, 1040);
    let mut commands = vec![Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut commands, 1);
    let gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let prepared = gpu.prepare(&mut frame, &mut ui, &shell, 1050, 4).unwrap();
    assert!(prepared.current(&ui, &shell, 1, 4));
    ui.activate(Action::AppearanceColor(C::OrbTwo), 1060);
    assert!(
        !prepared.current(&ui, &shell, 1, 4),
        "the old colour route cannot be submitted after retargeting"
    );
    let before = ui.desktop().appearance();
    ui.pointer(s.track.x + s.track.w, s.track.y, Phase::Move, &shell, 1080);
    ui.pointer(s.track.x + s.track.w, s.track.y, Phase::Up, &shell, 1100);
    assert_eq!(
        ui.desktop().appearance(),
        before,
        "a capture cannot move to a new colour owner"
    );
}

#[test]
fn public_parallax_keeps_the_real_parent_and_freezes_under_controls() {
    let shell = Shell::new();
    for hand in Handedness::ALL {
        let mut ui = UiState::new();
        ui.activate(Action::Handedness(hand), 0);
        assert_eq!(
            ui.wallpaper_offset(0),
            gen_graphics::wallpaper::Offset::default()
        );
        ui.navigate(Screen::Applications, 100);
        tick(&mut ui, &shell, 500);
        let offset = ui.wallpaper_offset(500);
        assert_eq!(offset.x, hand.direction(18));
        assert_eq!(offset.y, 6);
        ui.open(Modal::Controls, 600);
        for now in [620, 700, 900] {
            tick(&mut ui, &shell, now);
            assert_eq!(ui.wallpaper_offset(now), offset);
        }
        ui.close(1000);
        tick(&mut ui, &shell, 1400);
        ui.activate(Action::Launch(gen_app_contract::AppId::Notes), 1500);
        assert_eq!(ui.wallpaper_offset(1560), offset);
        ui.activate(Action::Home, 1900);
        tick(&mut ui, &shell, 2300);
        assert_eq!(ui.screen(), Screen::Applications);
        assert_eq!(ui.wallpaper_offset(2300), offset);
        ui.activate(Action::GraphicsMode(Mode::Low), 2400);
        assert_eq!(
            ui.wallpaper_offset(2400),
            gen_graphics::wallpaper::Offset::default()
        );
    }
}

#[test]
fn global_style_reaches_app_shells_and_composed_sources_keep_their_own_coordinates() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::AppearanceColor(C::Glass), 0);
    for (kind, v) in [(Slider::Red, 82), (Slider::Green, 153), (Slider::Blue, 204)] {
        ui.activate(Action::SettingsSlider(kind, v), 0);
    }
    ui.activate(Action::SettingsSlider(Slider::Transparency, 90), 0);
    ui.navigate(Screen::Applications, 100);
    tick(&mut ui, &shell, 500);
    let mut commands = vec![Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut commands, 1);
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    gpu.render(&mut frame, &mut ui, &shell, 500, 4);
    let expected = Rgb::channels(82, 153, 204).value();
    let style = ui.desktop().appearance().glass;
    let recipes = [32, 56].map(|alpha| {
        let material =
            gen_graphics::glass::Glass::new(style.refraction(), expected, style.opacity(alpha))
                .with_surface_reflection();
        (material.tint, i32::from(material.tint_alpha))
    });
    let mut optics = 0;
    for command in frame.commands().unwrap() {
        if let Command::Draw(draw) = command
            && draw.primitive == Primitive::Glass
            && draw.image == ImageId::WALLPAPER
        {
            assert!(recipes.contains(&(draw.top, draw.parameters[4])));
            optics += 1;
        }
    }
    assert!(
        optics >= 7,
        "shared app badges and launcher controls must inherit the global glass style"
    );
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 520);
    assert_eq!(renderer.wallpaper_palette(), Visual::DEFAULT.wallpaper);
}

#[test]
fn native_concentration_adjusts_optics_while_outline_and_reset_have_separate_owners() {
    for hand in Handedness::ALL {
        let shell = Shell::new();
        let mut ui = UiState::new();
        ui.activate(Action::ReducedMotion, 0);
        ui.activate(Action::Handedness(hand), 0);
        ui.activate(Action::AppearanceTheme(Theme::Ocean), 0);
        let wallpaper = ui.desktop().appearance().wallpaper;
        ui.navigate(Page::Glass.screen(), 100);
        let s = ui.settings_slider(Slider::Concentration, 120).unwrap();
        assert!(ui.settings_viewport(120).contains(s.track.x, s.track.y));
        ui.pointer(s.x(0), s.track.y, Phase::Down, &shell, 140);
        ui.pointer(s.x(73), s.track.y + 3, Phase::Move, &shell, 160);
        ui.pointer(s.x(73), s.track.y + 3, Phase::Up, &shell, 180);
        let style = ui.desktop().appearance().glass;
        assert_eq!(
            (
                style.refraction(),
                style.transparency(),
                style.border(),
                style.concentration()
            ),
            (90, 100, 0, 73)
        );
        assert_eq!(ui.desktop().appearance().wallpaper, wallpaper);
        ui.activate(Action::SettingsSlider(Slider::GlassBorder, 4), 200);
        assert_eq!(ui.desktop().appearance().glass.concentration(), 73);
        ui.activate(Action::ResetGlass, 220);
        assert_eq!(
            ui.desktop().appearance().glass,
            gen_desktop::appearance::GlassStyle::DEFAULT
        );
        assert_eq!(
            ui.desktop().appearance().wallpaper,
            wallpaper,
            "reset glass keeps the wallpaper palette"
        );
        assert_eq!(ui.desktop().handedness(), hand);
        let revision = ui.desktop().revision();
        ui.activate(Action::ResetGlass, 240);
        assert_eq!(
            ui.desktop().revision(),
            revision,
            "resetting the current defaults is idempotent"
        );
    }
}
