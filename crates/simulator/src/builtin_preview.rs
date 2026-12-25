//! Real built-in app models and Gen-UIX scenes, using isolated host fixtures.
use gen_app_contract::{AppError, Resource, Text, scene::AppEvent};
use gen_builtin_apps::{Kind, Services, handle};
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{Action, Renderer, Screen, UiState};
use std::{io, path::Path};

#[derive(Default)]
pub(super) struct Store(Option<Vec<u8>>);
impl Services for Store {
    fn read(&mut self, out: &mut [u8]) -> Result<usize, AppError> {
        let bytes = self.0.as_ref().ok_or(AppError::NotFound)?;
        out[..bytes.len()].copy_from_slice(bytes);
        Ok(bytes.len())
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        self.0 = Some(bytes.to_vec());
        Ok(())
    }
    fn resource(&mut self, _: Resource) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
}
fn edit(kind: Kind, id: u16, text: &str, store: &mut Store) {
    handle(
        kind,
        AppEvent::TextChanged(id, Text::new(text).unwrap()),
        store,
    );
}
pub fn export(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    for kind in [
        Kind::Phone,
        Kind::Contacts,
        Kind::Notes,
        Kind::Messages,
        Kind::Camera,
        Kind::Atlas,
    ] {
        let mut store = Store::default();
        match kind {
            Kind::Phone => edit(kind, 1, "+33 6 12 34 56 78", &mut store),
            Kind::Contacts => {
                for (name, number) in [
                    ("Alice Martin", "0612345678"),
                    ("Hélène Durand", "0698765432"),
                    ("Noah Bernard", "0123456789"),
                ] {
                    handle(kind, AppEvent::Activate(31), &mut store);
                    edit(kind, 1, name, &mut store);
                    edit(kind, 2, number, &mut store);
                    handle(kind, AppEvent::Activate(30), &mut store);
                }
            }
            Kind::Notes => edit(
                kind,
                1,
                "Préparer le voyage. Réserver les billets et noter les idées du week-end.",
                &mut store,
            ),
            Kind::Messages => {
                edit(kind, 1, "+33 6 12 34 56 78", &mut store);
                edit(
                    kind,
                    2,
                    "On se retrouve à 18 h ? Je termine et je vous rejoins.",
                    &mut store,
                );
            }
            _ => {}
        }
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.set_status(status);
        ui.activate(Action::Launch(kind.id()), 1000);
        ui.show_application(kind.id(), handle(kind, AppEvent::Resume, &mut store), 1000);
        renderer.render(pixels, &mut ui, &shell, 1500);
        super::save_frame(
            &dir.join(format!("ui-app-{}.ppm", format!("{kind:?}").to_lowercase())),
            pixels,
        )?;
        if kind == Kind::Contacts {
            ui.show_application(
                kind.id(),
                handle(kind, AppEvent::Activate(40), &mut store),
                1600,
            );
            renderer.render(pixels, &mut ui, &shell, 1700);
            super::save_frame(&dir.join("ui-app-contacts-editor.ppm"), pixels)?;
        }
        if kind == Kind::Notes {
            use gen_app_contract::scene::{ViewChrome, Visibility};
            for (name, header) in [
                ("header", Visibility::Visible),
                ("immersive", Visibility::Hidden),
            ] {
                let mut scene = handle(kind, AppEvent::Resume, &mut store);
                scene.chrome = ViewChrome {
                    can_go_back: false,
                    system_header: header,
                    titlebar: Visibility::Hidden,
                };
                ui.show_application(kind.id(), scene, 1550);
                renderer.render(pixels, &mut ui, &shell, 1550);
                super::save_frame(&dir.join(format!("ui-app-notes-{name}.ppm")), pixels)?;
            }
            ui.show_application(kind.id(), handle(kind, AppEvent::Resume, &mut store), 1580);
            ui.activate(Action::FocusApplication(1), 1600);
            renderer.render(pixels, &mut ui, &shell, 1900);
            super::save_frame(&dir.join("ui-app-notes-keyboard.ppm"), pixels)?;
        }
    }
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_status(status);
    ui.navigate(Screen::Settings, 1000);
    renderer.render(pixels, &mut ui, &shell, 1500);
    super::save_frame(&dir.join("ui-app-settings.ppm"), pixels)
}
