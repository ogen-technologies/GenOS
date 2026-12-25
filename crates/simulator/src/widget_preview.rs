//! Short, focused review of continuous widget scrolling through real events.
use gen_desktop::{
    data::Field,
    widgets::{CAPACITY, Plan, Widget},
};
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{Phase, Renderer, Screen, UiState};
use std::{fs, io, path::Path};

pub fn export(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.set_status(status);
    let mut items = [None; CAPACITY];
    for (i, item) in items.iter_mut().enumerate() {
        *item = Some(Widget::new(
            [Field::Uptime, Field::Accesses, Field::Decisions][i % 3],
            i as u8,
        ));
    }
    ui.apply_widget_plan(Plan { version: 1, items })
        .expect("valid preview board");
    ui.navigate(Screen::Widgets, 0);
    let motion = dir.join("widget-scroll-motion");
    fs::create_dir_all(&motion)?;
    renderer.render(pixels, &mut ui, &shell, 300);
    super::save_frame(&dir.join("ui-27-widgets-scroll-start.ppm"), pixels)?;
    super::save_frame(&motion.join("000.ppm"), pixels)?;
    ui.pointer(120, 570, Phase::Down, &shell, 300);
    for frame in 1..=10 {
        let now = 300 + frame * 20;
        ui.pointer(120, 570 - frame as i32 * 32, Phase::Move, &shell, now);
        renderer.render(pixels, &mut ui, &shell, now);
        super::save_frame(&motion.join(format!("{frame:03}.ppm")), pixels)?;
        if frame == 5 {
            super::save_frame(&dir.join("ui-28-widgets-scroll-drag.ppm"), pixels)?;
        }
    }
    ui.pointer(120, 250, Phase::Up, &shell, 500);
    for frame in 11..=21 {
        renderer.render(pixels, &mut ui, &shell, 300 + frame * 20);
        super::save_frame(&motion.join(format!("{frame:03}.ppm")), pixels)?;
    }
    super::save_frame(&dir.join("ui-29-widgets-scroll-end.ppm"), pixels)?;
    Ok(())
}
