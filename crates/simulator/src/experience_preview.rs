//! Reviewable animation sequences driven by real pointer events, without mock UI.
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{Action, Phase, Renderer, Screen, UiState};
use std::{fs, io, path::Path};

fn search_motion(
    status: DeviceStatus,
    mut frame: impl FnMut(&mut UiState, &Shell, u64, usize) -> io::Result<()>,
) -> io::Result<()> {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_status(status);
    for index in 0..=51 {
        let now = index as u64 * 20;
        match index {
            1 => {
                let target = ui.launcher_layout(now).search;
                super::tap(&mut ui, &shell, target, now);
                assert!(ui.search_active());
            }
            16..=20 => {
                assert_eq!(
                    ui.activate(Action::Character(b"notes"[index - 16] as char), now),
                    None
                );
            }
            38 => {
                let target = ui.search_layout(now).close;
                super::tap(&mut ui, &shell, target, now);
                assert!(!ui.search_active());
            }
            _ => {}
        }
        frame(&mut ui, &shell, now, index)?;
        match index {
            14 => assert_eq!(ui.search_progress(now), 1024),
            21 => {
                assert_eq!(ui.query().as_str(), "notes");
                assert!(ui.local_search_count() > 0);
            }
            51 => assert!(!ui.search_visible(), "close returns to the Home capsule"),
            _ => {}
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
    let shell = Shell::new();
    for (name, direction) in [("widgets-motion", 1), ("apps-motion", -1)] {
        let directory = dir.join(name);
        fs::create_dir_all(&directory)?;
        let mut ui = UiState::new();
        ui.set_status(status);
        let mut index = 0;
        for leg in 0..2 {
            let now = leg * 1000;
            let direction = if leg == 0 { direction } else { -direction };
            let travel = gen_ui::WIDTH as i32 - 20;
            let start = if direction > 0 {
                10
            } else {
                gen_ui::WIDTH as i32 - 10
            };
            let y = gen_ui::HEIGHT as i32 * 3 / 4;
            ui.pointer(start, y, Phase::Down, &shell, now);
            for step in 0..=20 {
                if step > 0 {
                    ui.pointer(
                        start + direction * step * travel / 20,
                        y,
                        Phase::Move,
                        &shell,
                        now + step as u64 * 16,
                    );
                }
                renderer.render(pixels, &mut ui, &shell, now + step as u64 * 16);
                super::save_frame(&directory.join(format!("{index:03}.ppm")), pixels)?;
                index += 1;
            }
            ui.pointer(start + direction * travel, y, Phase::Up, &shell, now + 320);
            for step in 1..=16 {
                renderer.render(pixels, &mut ui, &shell, now + 320 + step * 16);
                super::save_frame(&directory.join(format!("{index:03}.ppm")), pixels)?;
                index += 1;
            }
            assert_eq!(
                ui.screen(),
                if leg == 1 {
                    Screen::Home
                } else if direction > 0 {
                    Screen::Widgets
                } else {
                    Screen::Applications
                },
                "preview swipe must reach its destination"
            );
        }
    }
    let directory = dir.join("search-motion");
    fs::create_dir_all(&directory)?;
    search_motion(status, |ui, shell, now, index| {
        renderer.render(pixels, ui, shell, now);
        super::save_frame(&directory.join(format!("{index:03}.ppm")), pixels)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn search_preview_expands_types_and_closes_the_same_control() {
        let mut render = crate::test_frames();
        let mut progress = Vec::new();
        super::search_motion(gen_ui::UiState::new().status(), |ui, shell, now, _| {
            render(ui, shell, now);
            progress.push(ui.search_progress(now));
            Ok(())
        })
        .unwrap();
        assert!(progress[..14].windows(2).any(|pair| pair[1] > pair[0]));
        assert!(progress[38..].windows(2).any(|pair| pair[1] < pair[0]));
    }
}
