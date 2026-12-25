//! Real library transitions, nested folders and direct search on an isolated desktop.
use gen_desktop::{
    Desktop,
    catalog::AppId,
    orbit::{FolderId, Item},
    preferences::MAX_BYTES,
    search::SearchContext,
};
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{Action, Renderer, Screen, UiState};
use std::{io, path::Path};

enum Step {
    Library,
    Folder(FolderId),
    Parent,
    Search,
}

fn play(
    status: DeviceStatus,
    mut frame: impl FnMut(&mut UiState, &Shell, u64, &str, u64) -> io::Result<()>,
) -> io::Result<()> {
    let shell = Shell::new();
    let mut desktop = Desktop::new();
    for app in [AppId::Phone, AppId::Contacts, AppId::Messages] {
        desktop.place_shortcut(Item::App(app), None).unwrap();
    }
    let work = desktop.group_favorite(AppId::Notes, "Travail").unwrap();
    let child = desktop.create_folder(Some(work), "Échanges").unwrap();
    for app in [AppId::Atlas, AppId::Camera] {
        desktop.place_shortcut(Item::App(app), Some(work)).unwrap();
    }
    for app in [AppId::Phone, AppId::Messages] {
        desktop.place_shortcut(Item::App(app), Some(child)).unwrap();
    }
    let mut bytes = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_status(status);
    ui.restore_preferences(&bytes[..n]).unwrap();
    for (step, start, duration, name, level) in [
        (Step::Library, 1000, 240, "open", None),
        (Step::Folder(work), 1600, 340, "enter", Some(work)),
        (Step::Folder(child), 2200, 340, "child", Some(child)),
        (Step::Parent, 2800, 340, "back", Some(work)),
        (Step::Parent, 3400, 340, "root", None),
        (Step::Search, 4000, 240, "search", None),
    ] {
        let layout = ui.launcher_layout(start);
        match step {
            Step::Library => ui.navigate(Screen::Applications, start),
            Step::Folder(id) => {
                // The current catalogue presents groups in separate shelves;
                // legacy favorite aliases have no touch target. Preview the
                // typed navigation intent, retaining the real route animation.
                ui.activate(Action::Folder(id), start);
            }
            Step::Parent => {
                ui.key(gen_hal::KeyCode::Escape, start);
            }
            Step::Search => {
                super::tap(&mut ui, &shell, layout.search, start);
                assert!(ui.search_active(), "rail search must open directly");
                for c in "notes".chars() {
                    assert_eq!(ui.activate(Action::Character(c), start), None);
                }
                assert_eq!(ui.search_context(), SearchContext::Applications(None));
                assert_eq!(ui.query().as_str(), "notes");
                assert!(ui.local_search_count() > 0);
            }
        }
        assert_eq!(ui.screen(), Screen::Applications);
        assert_eq!(ui.modal(), None);
        assert_eq!(ui.radial_level(), level, "folder stage {name}");
        for elapsed in (0..=duration).step_by(20) {
            frame(&mut ui, &shell, start + elapsed, name, elapsed)?;
        }
    }
    Ok(())
}

pub fn export(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    play(status, |ui, shell, now, name, elapsed| {
        renderer.render(pixels, ui, shell, now);
        super::save_frame(
            &dir.join(format!("folder-{name}/{:03}.ppm", elapsed / 20)),
            pixels,
        )?;
        if elapsed == 80
            || elapsed
                == if name == "open" || name == "search" {
                    240
                } else {
                    340
                }
        {
            super::save_frame(
                &dir.join(format!("ui-folder-{name}-{elapsed:03}.ppm")),
                pixels,
            )?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn folder_preview_visits_nested_levels_and_opens_catalogue_search() {
        let mut render = crate::test_frames();
        let mut stages = Vec::new();
        super::play(
            gen_ui::UiState::new().status(),
            |ui, shell, now, name, elapsed| {
                render(ui, shell, now);
                if elapsed == 0 {
                    stages.push(name.to_owned());
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(stages, ["open", "enter", "child", "back", "root", "search"]);
    }
}
