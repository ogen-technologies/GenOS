//! Deterministic profiles and host-only cost comparison, never tablet FPS.
use gen_system::graphics::Mode;
use gen_ui::{Action, Modal, Renderer, Screen, UiState};
use std::{fs, io, path::Path, time::Instant};
pub fn export(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: gen_hal::status::DeviceStatus,
) -> io::Result<()> {
    let mut shell = gen_shell::Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut report = String::from(
        "{\"schema\":1,\"kind\":\"host-software-profile-comparison\",\"native_hardware_measured\":false,\"profiles\":[",
    );
    for (i, (mode, name)) in [
        (Mode::Maximum, "maximum"),
        (Mode::Balanced, "balanced"),
        (Mode::Low, "low"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut ui = UiState::new();
        ui.set_status(status);
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.navigate(Screen::Applications, 0);
        renderer.render(pixels, &mut ui, &shell, 1000);
        super::save_frame(&dir.join(format!("{name}-apps.ppm")), pixels)?;
        let now = Instant::now();
        for _ in 0..8 {
            renderer.render(pixels, &mut ui, &shell, 1000);
        }
        let micros = now.elapsed().as_micros() / 8;
        if i > 0 {
            report.push(',');
        }
        report.push_str(&format!(
            "{{\"profile\":\"{name}\",\"full_library_mean_us\":{micros}}}"
        ));
        ui.navigate(Screen::Settings, 1200);
        ui.open(Modal::Preferences, 1200);
        renderer.render(pixels, &mut ui, &shell, 1600);
        super::save_frame(&dir.join(format!("{name}-settings.ppm")), pixels)?;
    }
    report.push_str("]}\n");
    fs::write(dir.join("host-cost.json"), report)
}
