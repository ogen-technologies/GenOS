//! Preview sequences use the same pointer events and renderer as the kernel.
use gen_desktop::catalog::Control;
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{Modal, Phase, Renderer, UiState, layout};
use std::{io, path::Path};

enum Frame {
    Motion(usize),
    Reorder(usize),
    Still(&'static str),
}

fn play(
    mut status: DeviceStatus,
    mut frame: impl FnMut(&mut UiState, &Shell, u64, Frame) -> io::Result<()>,
) -> io::Result<()> {
    let shell = Shell::new();
    let mut ui = UiState::new();
    // Explicit preview fixture: no hardware measurement is claimed.
    status.battery_percent = Some(73);
    status.external_power = Some(true);
    ui.set_status(status);
    frame(&mut ui, &shell, 0, Frame::Motion(0))?;
    let x = gen_ui::WIDTH as i32 / 4;
    let y = layout::HEADER_CENTER_Y;
    ui.pointer(x, y, Phase::Down, &shell, 100);
    for i in 1..=12 {
        ui.pointer(x, y + i * 20, Phase::Move, &shell, 100 + i as u64 * 20);
        frame(
            &mut ui,
            &shell,
            100 + i as u64 * 20,
            Frame::Motion(i as usize),
        )?;
    }
    ui.pointer(x, y + 240, Phase::Up, &shell, 340);
    for i in 1..=12 {
        frame(
            &mut ui,
            &shell,
            340 + i * 20,
            Frame::Motion(12 + i as usize),
        )?;
    }
    assert_eq!(ui.modal(), Some(Modal::Controls));
    assert!(
        ui.controls_expanded(580),
        "header pull must fully open Controls"
    );

    // Preview insertion and neighbor reflow with the same public slot geometry.
    let source = ui.control_rect(Control::Bluetooth, 900);
    let target = ui.controls_layout(900).pool(4);
    let (sx, sy) = (source.x + 30, source.y + 30);
    let (tx, ty) = (target.x + 30, target.y + 30);
    let before = *ui.desktop().controls();
    ui.pointer(sx, sy, Phase::Down, &shell, 900);
    ui.pointer(sx, sy, Phase::Move, &shell, 1360);
    ui.pointer(tx, ty, Phase::Move, &shell, 1400);
    for i in 0..=12 {
        frame(&mut ui, &shell, 1400 + i * 16, Frame::Reorder(i as usize))?;
    }
    frame(
        &mut ui,
        &shell,
        1592,
        Frame::Still("ui-18-control-grid-target"),
    )?;
    assert_eq!(ui.desktop().controls(), &before, "hover is never persisted");
    ui.pointer(tx, ty, Phase::Up, &shell, 1600);
    for i in 0..=12 {
        frame(
            &mut ui,
            &shell,
            1600 + i * 16,
            Frame::Reorder(13 + i as usize),
        )?;
    }
    assert_eq!(
        ui.desktop().controls().pool_index(Control::Bluetooth),
        Some(4)
    );
    frame(
        &mut ui,
        &shell,
        1800,
        Frame::Still("ui-19-control-grid-reordered"),
    )?;

    // Use the reordered grid and the actual expanded favorite destination.
    let target = ui
        .controls_layout(1900)
        .control(ui.desktop().controls(), Control::Bluetooth);
    let before = *ui.desktop().shortcuts();
    ui.pointer(
        target.x + target.w / 2,
        target.y + target.h / 2,
        Phase::Down,
        &shell,
        1900,
    );
    // Report the stationary hold before moving; a coalesced move cancels it.
    ui.pointer(
        target.x + target.w / 2,
        target.y + target.h / 2,
        Phase::Move,
        &shell,
        2360,
    );
    ui.pointer(
        gen_ui::WIDTH as i32 / 2,
        gen_ui::HEIGHT as i32 / 2,
        Phase::Move,
        &shell,
        2400,
    );
    frame(&mut ui, &shell, 2400, Frame::Still("ui-15-control-drag"))?;
    assert_eq!(
        *ui.desktop().shortcuts(),
        before,
        "drag does not pin until release"
    );
    let slot = ui.controls_layout(2450).favorite_slot(4);
    let (x, y) = (slot.x + slot.w / 2, slot.y + slot.h / 2);
    ui.pointer(x, y, Phase::Move, &shell, 2450);
    ui.pointer(x, y, Phase::Up, &shell, 2460);
    assert_eq!(ui.desktop().shortcuts()[4], Some(Control::Bluetooth));
    frame(&mut ui, &shell, 2680, Frame::Still("ui-16-control-pinned"))?;

    // Expanded favorites live in the same grid as the other controls.
    let target = ui
        .controls_layout(2800)
        .control(ui.desktop().controls(), Control::Bluetooth);
    let (x, y) = (target.x + target.w / 2, target.y + target.h / 2);
    ui.pointer(x, y, Phase::Down, &shell, 2800);
    frame(
        &mut ui,
        &shell,
        3260,
        Frame::Still("ui-17-control-returned"),
    )?;
    assert_eq!(
        ui.desktop().shortcuts()[4],
        None,
        "stationary hold unpins the control"
    );
    assert_eq!(ui.pointer(x, y, Phase::Up, &shell, 3270), None);
    assert!(!ui.desktop().shortcuts().contains(&Some(Control::Bluetooth)));
    Ok(())
}

pub fn export(
    dir: &Path,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    status: DeviceStatus,
) -> io::Result<()> {
    play(status, |ui, shell, now, frame| {
        renderer.render(pixels, ui, shell, now);
        let path = match frame {
            Frame::Motion(index) => dir.join(format!("controls-motion/{index:03}.ppm")),
            Frame::Reorder(index) => dir.join(format!("controls-reorder/{index:03}.ppm")),
            Frame::Still(name) => dir.join(format!("{name}.ppm")),
        };
        super::save_frame(&path, pixels)
    })?;
    play_private(status, |ui, shell, now, name, index| {
        renderer.render(pixels, ui, shell, now);
        super::save_frame(
            &dir.join(format!("controls-{name}-motion/{index:03}.ppm")),
            pixels,
        )
    })
}

/// The same native Contacts scene and system Settings route as on the device.
/// These fixtures never mount a user vault or contact a service.
fn play_private(
    status: DeviceStatus,
    mut frame: impl FnMut(&mut UiState, &Shell, u64, &str, usize) -> io::Result<()>,
) -> io::Result<()> {
    use gen_app_contract::scene::AppEvent;
    use gen_builtin_apps::{Kind, handle};
    use gen_ui::{Action, Screen};
    let shell = Shell::new();
    for name in ["contacts", "settings"] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.set_status(status);
        if name == "contacts" {
            let scene = handle(
                Kind::Contacts,
                AppEvent::Start,
                &mut crate::builtin_preview::Store::default(),
            );
            ui.activate(Action::Launch(Kind::Contacts.id()), 0);
            ui.show_application(Kind::Contacts.id(), scene, 0);
        } else {
            ui.navigate(Screen::Settings, 0);
        }
        frame(&mut ui, &shell, 900, name, 0)?;
        ui.open(Modal::Controls, 1000);
        for (index, delta) in [0, 20, 50, 90, 140, 200, 400].into_iter().enumerate() {
            frame(&mut ui, &shell, 1000 + delta, name, index + 1)?;
        }
        ui.close(1600);
        for (index, delta) in [0, 40, 80, 140, 220, 400].into_iter().enumerate() {
            frame(&mut ui, &shell, 1600 + delta, name, index + 8)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn controls_private_previews_record_native_and_system_underlays() {
        let mut render = crate::test_frames();
        let mut frames = 0;
        super::play_private(gen_ui::UiState::new().status(), |ui, shell, now, _, _| {
            render(ui, shell, now);
            frames += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(frames, 28);
    }
    #[test]
    fn controls_preview_opens_reorders_pins_and_unpins_bluetooth() {
        let mut render = crate::test_frames();
        let mut stills = 0;
        super::play(gen_ui::UiState::new().status(), |ui, shell, now, frame| {
            render(ui, shell, now);
            if matches!(frame, super::Frame::Still(_)) {
                stills += 1;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(stills, 5);
    }
}
