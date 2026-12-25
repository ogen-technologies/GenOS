//! Deterministic settings captures driven by native routes and local input.
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_system::setup::{BootPhase, Projection};
use gen_ui::{Action, Renderer, Screen, UiState, settings::SettingsPage as Page};
use std::{io, path::Path};
fn play(
    mut frame: impl FnMut(&mut UiState, &Shell, u64, &str) -> io::Result<()>,
) -> io::Result<()> {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut status = ui.status();
    status.utc_seconds = Some(super::launcher_preview::CLOCK);
    status.battery_percent = Some(76);
    status.battery_millivolts = Some(3982);
    status.external_power = Some(false);
    ui.set_status(status);
    ui.system_projection(
        Projection {
            phase: BootPhase::Ready,
            ..Projection::LOADING
        },
        0,
    );
    ui.navigate(Screen::Settings, 100);
    frame(&mut ui, &shell, 500, "settings-home")?;
    for i in 0..8 {
        ui.key(KeyCode::Down, 600 + i);
    }
    frame(&mut ui, &shell, 700, "settings-sections")?;
    for (i, (page, name)) in [
        (Page::General, "settings-general"),
        (Page::Display, "settings-display"),
        (Page::Graphics, "settings-graphics"),
        (Page::Privacy, "settings-privacy"),
        (Page::Applications, "settings-applications"),
        (Page::Security, "settings-security"),
        (Page::Battery, "settings-battery"),
        (Page::WidgetData, "settings-widgets"),
    ]
    .into_iter()
    .enumerate()
    {
        let now = 1000 + i as u64 * 1000;
        ui.navigate(page.screen(), now);
        frame(&mut ui, &shell, now + 400, name)?;
    }
    ui.navigate(Screen::Settings, 10000);
    ui.activate(Action::SettingsFocus, 10400);
    for (i, c) in "confidentialité".chars().enumerate() {
        ui.key(KeyCode::Character(c), 10410 + i as u64);
    }
    frame(&mut ui, &shell, 10800, "settings-search")?;
    ui.activate(Action::SettingsResult(0), 11000);
    frame(&mut ui, &shell, 11400, "settings-search-destination")?;
    ui.navigate(Page::TimeZone.screen(), 12000);
    ui.activate(Action::SettingsFocus, 12400);
    for (i, c) in "paris".chars().enumerate() {
        ui.key(KeyCode::Character(c), 12410 + i as u64);
    }
    frame(&mut ui, &shell, 12800, "settings-timezone")?;
    ui.close(13000);
    ui.navigate(Page::General.screen(), 13500);
    frame(&mut ui, &shell, 13900, "settings-transition-origin")?;
    ui.navigate(Page::Keyboard.screen(), 14000);
    for i in 0..=14 {
        frame(
            &mut ui,
            &shell,
            14000 + i * 20,
            &format!("settings-forward/{i:03}"),
        )?;
    }
    ui.close(14500);
    for i in 0..=14 {
        frame(
            &mut ui,
            &shell,
            14500 + i * 20,
            &format!("settings-back/{i:03}"),
        )?;
    }
    Ok(())
}
pub fn export(dir: &Path, renderer: &mut Renderer<'_>, pixels: &mut [u32]) -> io::Result<()> {
    play(|ui, shell, now, name| {
        renderer.render(pixels, ui, shell, now);
        super::save_frame(&dir.join(format!("{name}.ppm")), pixels)
    })
}
#[cfg(test)]
mod tests {
    #[test]
    fn every_capture_and_interrupted_path_fits_the_gpu_budget() {
        let mut render = crate::test_frames();
        super::play(|ui, shell, now, _| {
            render(ui, shell, now);
            Ok(())
        })
        .unwrap();
    }
}
