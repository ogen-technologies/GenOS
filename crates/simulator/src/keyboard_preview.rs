//! Real touch and timer sequences for keyboard review, without synthetic text UI.
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{
    Action, Phase, Renderer, UiState,
    keyboard::{Key, layout},
};
use std::{fs, io, path::Path};

fn point(ui: &UiState, key: Key) -> (i32, i32) {
    let (_, r) = (0..layout::KEY_COUNT)
        .filter_map(|i| ui.keyboard().key_at(i))
        .find(|(k, _)| *k == key)
        .unwrap();
    (r.x + r.w / 2, r.y + r.h / 2)
}
fn tap(ui: &mut UiState, shell: &Shell, key: Key, now: u64) {
    let (x, y) = point(ui, key);
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 20);
}
pub fn export(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.set_status(status);
    ui.open_search(0);
    let motion = dir.join("keyboard-motion");
    fs::create_dir_all(&motion)?;
    for frame in 0..=15 {
        renderer.render(pixels, &mut ui, &shell, frame * 16);
        super::save_frame(&motion.join(format!("{frame:03}.ppm")), pixels)?;
    }
    super::save_frame(&dir.join("ui-18-keyboard.ppm"), pixels)?;
    let (x, y) = point(&ui, Key::Character('e'));
    ui.pointer(x, y, Phase::Down, &shell, 300);
    renderer.render(pixels, &mut ui, &shell, 700);
    if let Some(menu) = ui.keyboard().accents() {
        let x = menu.rect.x + 6 + 46 + 22;
        let y = menu.rect.y + 29;
        ui.pointer(x, y, Phase::Move, &shell, 720);
        renderer.render(pixels, &mut ui, &shell, 720);
        super::save_frame(&dir.join("ui-19-keyboard-accents.ppm"), pixels)?;
        ui.pointer(x, y, Phase::Up, &shell, 730);
    }
    tap(&mut ui, &shell, Key::Layer, 800);
    renderer.render(pixels, &mut ui, &shell, 950);
    super::save_frame(&dir.join("ui-20-keyboard-numbers.ppm"), pixels)?;
    tap(&mut ui, &shell, Key::Shift, 1000);
    renderer.render(pixels, &mut ui, &shell, 1150);
    super::save_frame(&dir.join("ui-21-keyboard-symbols.ppm"), pixels)?;
    tap(&mut ui, &shell, Key::Layer, 1200);
    tap(&mut ui, &shell, Key::Clear, 1260);
    for (i, c) in "Mes notes".chars().enumerate() {
        ui.activate(Action::Character(c), 1300 + i as u64 * 10);
    }
    let (x, y) = point(&ui, Key::Space);
    ui.pointer(x, y, Phase::Down, &shell, 1500);
    ui.pointer(x - 36, y, Phase::Move, &shell, 1540);
    renderer.render(pixels, &mut ui, &shell, 1540);
    super::save_frame(&dir.join("ui-22-keyboard-cursor.ppm"), pixels)?;
    ui.pointer(x - 36, y, Phase::Up, &shell, 1550);
    tap(&mut ui, &shell, Key::Hide, 1600);
    renderer.render(pixels, &mut ui, &shell, 1900);
    super::save_frame(&dir.join("ui-23-keyboard-hidden.ppm"), pixels)?;
    fade_preview(dir, renderer, pixels, status)?;
    variants(dir, renderer, pixels, status)?;
    Ok(())
}

fn variants(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    use gen_system::{
        graphics::Mode,
        locale::KeyboardLayout,
        setup::{BootPhase, Projection, Settings},
    };
    let shell = Shell::new();
    for (name, mode, contrast, keyboard) in [
        ("qwerty", Mode::Maximum, false, KeyboardLayout::Qwerty),
        ("balanced", Mode::Balanced, false, KeyboardLayout::Azerty),
        ("low", Mode::Low, false, KeyboardLayout::Azerty),
        ("contrast", Mode::Maximum, true, KeyboardLayout::Azerty),
    ] {
        let mut ui = UiState::new();
        ui.set_status(status);
        ui.system_projection(
            Projection {
                phase: BootPhase::Ready,
                settings: Settings {
                    keyboard,
                    high_contrast: contrast,
                    ..Settings::DEFAULT
                },
                ..Projection::LOADING
            },
            0,
        );
        // Select before mounting a secure persistence owner; this fixture is
        // solely an in-memory visual review, with no disk or account access.
        ui.set_secure_storage(false);
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.open_search(0);
        renderer.render(pixels, &mut ui, &shell, 300);
        super::save_frame(&dir.join(format!("keyboard-{name}.ppm")), pixels)?;
        tap(&mut ui, &shell, Key::Shift, 400);
        renderer.render(pixels, &mut ui, &shell, 550);
        super::save_frame(&dir.join(format!("keyboard-{name}-shift.ppm")), pixels)?;
    }
    Ok(())
}

fn fade_preview(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.set_status(status);
    ui.open_search(0);
    let (x, y) = point(&ui, Key::Character('r'));
    ui.pointer(x, y, Phase::Down, &shell, 300);
    renderer.render(pixels, &mut ui, &shell, 300);
    let motion = dir.join("keyboard-preview-fade");
    fs::create_dir_all(&motion)?;
    super::save_frame(&motion.join("000.ppm"), pixels)?;
    super::save_frame(&dir.join("ui-24-keyboard-preview-pressed.ppm"), pixels)?;
    ui.pointer(x, y, Phase::Up, &shell, 420);
    // GIF ticks are multiples of 10 ms: 30 ms samples preserve the real 450 ms.
    for (frame, elapsed) in (0..=gen_ui::keyboard::PREVIEW_FADE_MS)
        .step_by(30)
        .enumerate()
    {
        renderer.render(pixels, &mut ui, &shell, 420 + elapsed);
        super::save_frame(&motion.join(format!("{:03}.ppm", frame + 1)), pixels)?;
        if elapsed == 210 {
            super::save_frame(&dir.join("ui-25-keyboard-preview-fading.ppm"), pixels)?;
        }
    }
    super::save_frame(&dir.join("ui-26-keyboard-preview-finished.ppm"), pixels)?;
    Ok(())
}
