//! Actual software material, both on a diagnostic grid and in its native UI.
use gen_desktop::{
    appearance::{ColorTarget, REFRACTION_PRESETS, Theme},
    catalog::AppId,
};
use gen_graphics::glass::Glass;
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{
    Action, Backdrop, Canvas, Font, Phase, Rect, Renderer, Screen, UiState,
    app_icons::{self, Appearance, Identity},
    settings::{SettingsPage, Slider},
};
use std::{io, path::Path, time::Instant};

pub fn export(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    let mut backdrop = vec![0; gen_ui::PIXELS];
    for y in 0..gen_ui::HEIGHT {
        for x in 0..gen_ui::WIDTH {
            let grid = x % 160 % 16 < 2 || y % 16 < 2;
            let base = if (x % 160 < 80) ^ (y % 160 < 80) {
                0x244652
            } else {
                0x26324c
            };
            backdrop[y * gen_ui::WIDTH + x] = if grid { 0x579b99 } else { base };
        }
    }
    pixels.copy_from_slice(&backdrop);
    let mut c = Canvas::new(pixels, gen_ui::WIDTH, gen_ui::HEIGHT).unwrap();
    c.round_rect(Rect::new(0, 0, 480, 104), 0, 0x0d1824, 255);
    c.text(24, 20, "OGEN / VERRE OPTIQUE", Font::Heading, 0xf1f5fc);
    for (i, (level, title)) in REFRACTION_PRESETS.into_iter().enumerate() {
        let x = i as i32 * 160;
        c.centered(Rect::new(x, 72, 160, 24), title, Font::Label, 0x8df3d0);
        for (j, id) in [AppId::Camera, AppId::Phone].into_iter().enumerate() {
            app_icons::draw_on(
                &mut c,
                Rect::new(x + 32, 128 + j as i32 * 160, 96, 96),
                Identity::resolve(id, 0),
                Appearance {
                    refraction: level,
                    ..Appearance::default()
                },
                Some(Backdrop::Pixels(&backdrop)),
            );
        }
        for r in [
            Rect::new(x + 32, 448, 96, 96),
            Rect::new(x + 24, 624, 112, 64),
        ] {
            c.optical_glass(
                r,
                Backdrop::Pixels(&backdrop),
                r,
                r.h / 2,
                Glass::new(level, 0x182132, 55),
            );
        }
    }
    super::save_frame(&dir.join("ui-glass-materials.ppm"), pixels)?;
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.set_status(status);
    for (i, (level, _)) in REFRACTION_PRESETS.into_iter().enumerate() {
        let now = 1000 + i as u64 * 1000;
        ui.activate(Action::Refraction(level), now);
        ui.navigate(Screen::Applications, now);
        renderer.render(pixels, &mut ui, &shell, now + 400);
        super::save_frame(
            &dir.join(format!("ui-glass-library-{level:03}.ppm")),
            pixels,
        )?;
    }
    ui.activate(Action::ResetGlass, 5000);
    ui.navigate(Screen::Setting(SettingsPage::Glass), 5500);
    renderer.render(pixels, &mut ui, &shell, 5900);
    super::save_frame(&dir.join("ui-glass-settings.ppm"), pixels)?;
    ui.navigate(Screen::Setting(SettingsPage::Wallpaper), 6000);
    renderer.render(pixels, &mut ui, &shell, 6400);
    super::save_frame(&dir.join("ui-glass-themes.ppm"), pixels)?;
    for (i, theme) in Theme::ALL.into_iter().enumerate() {
        let now = 7000 + i as u64 * 1000;
        ui.activate(Action::AppearanceTheme(theme), now);
        ui.navigate(Screen::Home, now);
        renderer.render(pixels, &mut ui, &shell, now + 400);
        super::save_frame(
            &dir.join(format!(
                "ui-glass-theme-{}.ppm",
                ["ogen", "ocean", "dawn", "aurora"][i]
            )),
            pixels,
        )?;
    }
    ui.activate(Action::AppearanceColor(ColorTarget::Glass), 11000);
    for (kind, value) in [
        (Slider::Red, 110),
        (Slider::Green, 178),
        (Slider::Blue, 219),
        (Slider::Transparency, 91),
        (Slider::GlassBorder, 2),
    ] {
        ui.activate(Action::SettingsSlider(kind, value), 11100);
    }
    renderer.render(pixels, &mut ui, &shell, 11500);
    super::save_frame(&dir.join("ui-glass-custom-color.ppm"), pixels)?;
    ui.navigate(Screen::Home, 12000);
    renderer.render(pixels, &mut ui, &shell, 12400);
    super::save_frame(&dir.join("ui-glass-custom-home.ppm"), pixels)?;
    // Return to the original theme and controls before the gesture trace.
    ui.activate(Action::AppearanceTheme(Theme::Ogen), 12500);
    ui.activate(Action::ResetGlass, 12500);
    let folder = dir.join("glass-parallax");
    std::fs::create_dir_all(&folder)?;
    for pass in 0..4 {
        let start = 13000 + pass * 1000;
        let (from, to) = if matches!(pass, 0 | 3) {
            (420, 60)
        } else {
            (60, 420)
        };
        ui.pointer(from, 420, Phase::Down, &shell, start);
        for index in 0..=8 {
            let now = start + 20 + index * 20;
            let x = from + (to - from) * index as i32 / 8;
            ui.pointer(x, 420, Phase::Move, &shell, now);
            renderer.render(pixels, &mut ui, &shell, now);
            super::save_frame(
                &folder.join(format!("frame-{:03}.ppm", pass * 10 + index)),
                pixels,
            )?;
        }
        ui.pointer(to, 420, Phase::Up, &shell, start + 200);
        renderer.render(pixels, &mut ui, &shell, start + 600);
        super::save_frame(
            &folder.join(format!("frame-{:03}.ppm", pass * 10 + 9)),
            pixels,
        )?;
    }

    // Same native scene and fixed optical strength/transparency. Only the
    // crown concentration changes, independently of the zero-width outline.
    ui.navigate(Screen::Setting(SettingsPage::Glass), 18000);
    for (index, concentration) in [0, 50, 100].into_iter().enumerate() {
        let now = 18500 + index as u64 * 1000;
        ui.activate(
            Action::SettingsSlider(Slider::Concentration, concentration),
            now,
        );
        renderer.render(pixels, &mut ui, &shell, now + 400);
        super::save_frame(
            &dir.join(format!("ui-glass-crown-{concentration:03}.ppm")),
            pixels,
        )?;
    }
    let folder = dir.join("glass-concentration");
    std::fs::create_dir_all(&folder)?;
    for index in 0..=40u32 {
        let concentration = if index <= 20 {
            index * 5
        } else {
            (40 - index) * 5
        };
        let now = 22000 + u64::from(index) * 24;
        ui.activate(
            Action::SettingsSlider(Slider::Concentration, concentration as u8),
            now,
        );
        renderer.render(pixels, &mut ui, &shell, now);
        super::save_frame(&folder.join(format!("frame-{index:03}.ppm")), pixels)?;
    }

    // The same 16 icon backgrounds and destination, with no allocation in the loop.
    for level in [0, 45, 100] {
        let mut c = Canvas::new(pixels, gen_ui::WIDTH, gen_ui::HEIGHT).unwrap();
        let start = Instant::now();
        for _ in 0..100 {
            for i in 0..16 {
                let r = Rect::new(30 + (i % 4) * 112, 30 + (i / 4) * 112, 64, 64);
                c.optical_glass(
                    r,
                    Backdrop::Pixels(&backdrop),
                    r,
                    32,
                    Glass::new(level, 0x182132, 80),
                );
            }
            std::hint::black_box(&c);
        }
        println!(
            "GLASS_CPU strength={level} icons=16 mean_us={}",
            start.elapsed().as_micros() / 100
        );
    }
    Ok(())
}
