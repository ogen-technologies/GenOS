//! Review shared materials with real app scenes and interaction state.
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
    super::builtin_preview::export(dir, renderer, pixels, status)?;
    super::keyboard_preview::export(dir, renderer, pixels, status)?;
    let shell = Shell::new();
    for contrast in [false, true] {
        let mut ui = UiState::new();
        ui.set_status(status);
        ui.sync_applications(&shell);
        if contrast {
            ui.activate(Action::Contrast, 0);
        }
        ui.navigate(Screen::Applications, 100);
        renderer.render(pixels, &mut ui, &shell, 600);
        ui.open(Modal::AppMenu(gen_app_contract::AppId::Notes), 700);
        renderer.render(pixels, &mut ui, &shell, 1000);
        super::save_frame(
            &dir.join(format!(
                "ui-material-menu-{}.ppm",
                if contrast { "contrast" } else { "glass" }
            )),
            pixels,
        )?;
        ui.close(1100);
        renderer.render(pixels, &mut ui, &shell, 1850);
        let add = ui.launcher_layout(1900).library_add();
        super::tap(&mut ui, &shell, add, 1900);
        assert_eq!(ui.modal(), Some(Modal::OrbitEditor));
        renderer.render(pixels, &mut ui, &shell, 2200);
        super::save_frame(
            &dir.join(format!(
                "ui-material-folder-{}.ppm",
                if contrast { "contrast" } else { "glass" }
            )),
            pixels,
        )?;
        ui.close(2300);
        ui.open_search(2400);
        renderer.render(pixels, &mut ui, &shell, 3000);
        super::save_frame(
            &dir.join(format!(
                "ui-material-keyboard-{}.ppm",
                if contrast { "contrast" } else { "glass" }
            )),
            pixels,
        )?;
    }
    Ok(())
}
