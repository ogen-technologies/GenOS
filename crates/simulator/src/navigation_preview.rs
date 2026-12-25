//! Deterministic native frames at both endpoints and during push/pop.
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{Action, Modal, Renderer, Screen, UiState};
use std::{io, path::Path};

pub fn export(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_status(status);
    ui.navigate(Screen::Settings, 0);
    renderer.render(pixels, &mut ui, &shell, 400);
    ui.navigate(Screen::Privacy, 1000);
    for (now, name) in [
        (1000, "00-settings"),
        (1050, "01-open-privacy"),
        (1280, "02-privacy-list"),
    ] {
        renderer.render(pixels, &mut ui, &shell, now);
        super::save_frame(&dir.join(format!("ui-navigation-{name}.ppm")), pixels)?;
    }
    ui.activate(Action::InspectApp(gen_desktop::catalog::AppId::Atlas), 1600);
    for (now, name) in [
        (1600, "03-push-start"),
        (1650, "04-push-slide"),
        (1740, "05-push-end"),
        (1880, "06-app-access"),
    ] {
        renderer.render(pixels, &mut ui, &shell, now);
        super::save_frame(&dir.join(format!("ui-navigation-{name}.ppm")), pixels)?;
    }
    ui.close(2000);
    for (now, name) in [(2050, "07-back-slide"), (2280, "08-back-list")] {
        renderer.render(pixels, &mut ui, &shell, now);
        super::save_frame(&dir.join(format!("ui-navigation-{name}.ppm")), pixels)?;
    }
    ui.open(Modal::Preferences, 3000);
    renderer.render(pixels, &mut ui, &shell, 3300);
    super::save_frame(&dir.join("ui-navigation-09-preferences.ppm"), pixels)?;
    ui.close(3400);
    ui.navigate(Screen::Applications, 4000);
    renderer.render(pixels, &mut ui, &shell, 4400);
    ui.activate(Action::Launch(gen_desktop::catalog::AppId::Settings), 4500);
    renderer.render(pixels, &mut ui, &shell, 4900);
    ui.close(5000);
    for step in 0..=20 {
        renderer.render(pixels, &mut ui, &shell, 5000 + step * 20);
        super::save_frame(&dir.join(format!("settings-return/{step:03}.ppm")), pixels)?;
    }
    // Real native scene, using the same compositor and lifecycle as the device.
    let app = gen_builtin_apps::Kind::Notes;
    ui.activate(Action::Launch(app.id()), 5600);
    ui.show_application(
        app.id(),
        gen_builtin_apps::handle(
            app,
            gen_app_contract::scene::AppEvent::Start,
            &mut crate::builtin_preview::Store::default(),
        ),
        5600,
    );
    renderer.render(pixels, &mut ui, &shell, 6000);
    super::save_frame(&dir.join("ui-window-return-before.ppm"), pixels)?;
    ui.close(6100);
    for step in 0..=20 {
        renderer.render(pixels, &mut ui, &shell, 6100 + step * 20);
        super::save_frame(&dir.join(format!("window-return/{step:03}.ppm")), pixels)?;
    }
    Ok(())
}
