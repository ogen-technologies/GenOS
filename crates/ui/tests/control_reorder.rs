#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;

use gen_desktop::{Handedness, catalog::Control, controls::Destination};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_system::graphics::Mode;
use gen_ui::{Action, CACHE_PIXELS, Modal, PIXELS, Phase, Renderer, UiState};

fn hold(ui: &mut UiState, shell: &Shell, control: Control, now: u64) {
    let r = ui.control_rect(control, now);
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    assert_eq!(ui.pointer(x, y, Phase::Down, shell, now), None);
    assert_eq!(ui.pointer(x, y, Phase::Move, shell, now + 460), None);
    assert!(ui.controls_drop_target(x, y, now + 460).is_some());
}
fn grid_target(ui: &UiState, index: usize, now: u64) -> (i32, i32) {
    let r = ui.controls_layout(now).pool(index);
    (r.x + r.w / 2, r.y + r.h / 2)
}

#[test]
fn free_bottom_cell_preserves_holes_other_positions_and_saved_preferences() {
    let shell = Shell::new();
    for hand in Handedness::ALL {
        for mode in Mode::ALL {
            let mut ui = UiState::new();
            ui.activate(Action::Handedness(hand), 0);
            ui.activate(Action::GraphicsMode(mode), 0);
            ui.open(Modal::Controls, 100);
            let before = *ui.desktop().controls();
            hold(&mut ui, &shell, Control::Bluetooth, 400);
            let l = ui.controls_layout(900);
            let cell = l.visible_slots().last().unwrap();
            assert!(
                cell >= before.pool_span(),
                "the whole available height is usable"
            );
            let (x, y) = grid_target(&ui, cell, 900);
            ui.pointer(x, y, Phase::Move, &shell, 900);
            assert_eq!(
                ui.controls_drop_target(x, y, 900),
                Some(Destination::Grid(cell))
            );
            assert_eq!(ui.controls_arrangement().grid()[0], None);
            assert_eq!(ui.desktop().controls(), &before, "hover stays a projection");
            ui.pointer(x, y, Phase::Up, &shell, 920);
            let result = *ui.desktop().controls();
            assert_eq!(result.pool_index(Control::Bluetooth), Some(cell));
            assert_eq!(result.grid()[0], None);
            for control in before.pool().filter(|c| *c != Control::Bluetooth) {
                assert_eq!(result.pool_index(control), before.pool_index(control));
            }
            let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
            let n = ui.encode_preferences(&mut bytes);
            let mut restored = UiState::new();
            restored.restore_preferences(&bytes[..n]).unwrap();
            restored.open(Modal::Controls, 0);
            assert_eq!(restored.desktop().controls(), &result);
            assert_eq!(
                restored.control_rect(Control::Bluetooth, 1000),
                l.pool(cell)
            );
        }
    }
}

#[test]
fn grid_drop_previews_without_committing_then_persists_the_same_order_in_both_hands() {
    let shell = Shell::new();
    for hand in Handedness::ALL {
        for mode in Mode::ALL {
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.activate(Action::Handedness(hand), 0);
            ui.activate(Action::GraphicsMode(mode), 0);
            ui.open(Modal::Controls, 100);
            let before = *ui.desktop().controls();
            let revision = ui.desktop().revision();
            hold(&mut ui, &shell, Control::Bluetooth, 400);
            let (x, y) = grid_target(&ui, 4, 900);
            assert_eq!(ui.pointer(x, y, Phase::Move, &shell, 900), None);
            assert_eq!(
                ui.controls_drop_target(x, y, 900),
                Some(Destination::Grid(4))
            );
            assert_eq!(ui.desktop().controls(), &before);
            assert_eq!(ui.desktop().revision(), revision);
            assert_eq!(
                ui.controls_arrangement().pool_index(Control::Bluetooth),
                Some(4)
            );
            let preview = *ui.controls_arrangement();
            assert_eq!(ui.pointer(x, y, Phase::Up, &shell, 920), None);
            assert_eq!(ui.desktop().controls(), &preview);
            assert_eq!(ui.desktop().revision(), revision + 1);
            assert_eq!(ui.desktop().shortcuts(), before.favorites());
            assert_eq!(ui.controls_drop_target(x, y, 920), None);
            let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
            let n = ui.desktop().encode_preferences(&mut bytes, false, false);
            let restored = gen_desktop::Desktop::decode_preferences(&bytes[..n])
                .unwrap()
                .0;
            assert_eq!(restored.controls(), &preview);
        }
    }
}

#[test]
fn neighbor_reflow_retargets_from_visible_positions_and_release_settles_the_dragged_icon() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.open(Modal::Controls, 0);
    hold(&mut ui, &shell, Control::Bluetooth, 300);
    let from = ui.control_rect(Control::Contrast, 800);
    let target = grid_target(&ui, 4, 800);
    ui.pointer(target.0, target.1, Phase::Move, &shell, 800);
    assert_eq!(
        ui.control_rect(Control::Contrast, 800),
        from,
        "no jump on first hover"
    );
    let mid = ui.control_rect(Control::Contrast, 850);
    assert_ne!(mid, from);
    let target = grid_target(&ui, 1, 850);
    ui.pointer(target.0, target.1, Phase::Move, &shell, 850);
    assert_eq!(
        ui.control_rect(Control::Contrast, 850),
        mid,
        "reversal keeps its visible position"
    );
    let (x, y) = (target.0 + 8, target.1 + 12);
    ui.pointer(x, y, Phase::Up, &shell, 880);
    let r = ui.control_rect(Control::Bluetooth, 880);
    assert_eq!((r.x + 30, r.y + 30), (x, y));
    assert!(ui.animating(880));
    assert_eq!(
        ui.control_rect(Control::Bluetooth, 1100),
        ui.controls_layout(1100).pool(1)
    );
    assert!(
        !ui.animating(1100),
        "a settled grid must not keep a decorative wakeup"
    );
}

#[test]
fn canceled_outside_closed_and_locked_drags_never_change_persistent_placement() {
    let shell = Shell::new();
    for finish in 0..6 {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.open(Modal::Controls, 0);
        let before = *ui.desktop().controls();
        let revision = ui.desktop().revision();
        hold(&mut ui, &shell, Control::Bluetooth, 300);
        let (x, y) = grid_target(&ui, 3, 800);
        ui.pointer(x, y, Phase::Move, &shell, 800);
        match finish {
            0 => {
                ui.pointer(x, y, Phase::Cancel, &shell, 850);
            }
            1 => {
                let r = ui.controls_layout(850).brightness;
                ui.pointer(r.x + 24, r.y + 24, Phase::Up, &shell, 850);
            }
            2 => ui.close(850),
            3 => ui.clear_private_view(850),
            4 => {
                ui.pointer(-1, -1, Phase::Up, &shell, 850);
            }
            _ => {
                ui.pointer(i32::MIN, i32::MAX, Phase::Move, &shell, 850);
            }
        }
        assert_eq!(ui.desktop().controls(), &before);
        assert_eq!(ui.controls_arrangement(), &before);
        assert_eq!(ui.desktop().revision(), revision);
        assert!(ui.controls_drop_target(x, y, 900).is_none());
    }
}

#[test]
fn a_coalesced_release_uses_its_own_target_and_grid_preview_can_become_a_favorite() {
    let shell = Shell::new();
    for favorite in [false, true] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::ReducedMotion, 0);
        ui.open(Modal::Controls, 10);
        hold(&mut ui, &shell, Control::Bluetooth, 100);
        let (x, y) = grid_target(&ui, 3, 600);
        ui.pointer(x, y, Phase::Move, &shell, 600);
        let r = if favorite {
            ui.controls_layout(620).favorite_slot(2)
        } else {
            ui.controls_layout(620).pool(1)
        };
        ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Up, &shell, 620);
        if favorite {
            assert_eq!(ui.desktop().shortcuts()[2], Some(Control::Bluetooth));
            assert!(
                ui.desktop()
                    .controls()
                    .pool_index(Control::Microphone)
                    .is_some()
            );
        } else {
            assert_eq!(
                ui.desktop().controls().pool_index(Control::Bluetooth),
                Some(1)
            );
        }
        assert!(!ui.animating(620));
        for control in Control::ALL {
            assert_eq!(
                usize::from(ui.desktop().controls().is_pinned(control))
                    + ui.desktop()
                        .controls()
                        .pool()
                        .filter(|c| *c == control)
                        .count(),
                1
            );
        }
    }
}

#[test]
fn stationary_edge_drag_reveals_lower_rows_with_bounded_steps_and_cancel_restores_scroll() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.open(Modal::Controls, 0);
    for control in Control::ALL {
        ui.activate(Action::Unpin(control), 300);
    }
    let mut saved = [0; gen_desktop::preferences::MAX_BYTES];
    let size = ui.encode_preferences(&mut saved);
    let mut desktop = gen_desktop::Desktop::decode_preferences(&saved[..size])
        .unwrap()
        .0;
    desktop.move_control(Control::Activity, Destination::Grid(40));
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    ui.restore_preferences(&bytes[..n]).unwrap();
    let before = *ui.desktop().controls();
    hold(&mut ui, &shell, Control::Wifi, 400);
    let l = ui.controls_layout(900);
    let (x, y) = (l.pool(0).x + 30, l.grid_viewport.y + l.grid_viewport.h - 12);
    ui.pointer(x, y, Phase::Move, &shell, 900);
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    let mut previous = 0;
    for now in [900, 916, 932, 5000, 5016, 5032] {
        renderer.render(&mut pixels, &mut ui, &shell, now);
        let offset = ui.controls_scroll_offset();
        assert!(
            offset >= previous && offset - previous <= 8,
            "a delayed frame cannot jump a row"
        );
        previous = offset;
    }
    assert!(previous > 0);
    ui.pointer(x, y, Phase::Cancel, &shell, 5100);
    assert_eq!(ui.controls_scroll_offset(), 0);
    assert_eq!(ui.desktop().controls(), &before);
}

#[test]
fn drag_feedback_cpu_gpu_and_retargeting_allocate_nothing_and_reuse_the_backdrop() {
    let shell = Shell::new();
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    for mode in Mode::ALL {
        for contrast in [false, true] {
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.activate(Action::GraphicsMode(mode), 0);
            if contrast {
                ui.activate(Action::Contrast, 0);
            }
            ui.open(Modal::Controls, 100);
            let mut cpu = Renderer::new(&mut memory).unwrap();
            let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
            cpu.render(&mut pixels, &mut ui, &shell, 400);
            let blurs = cpu.stats().backdrop_blurs;
            let (_, counts) = allocations::measure(|| {
                hold(&mut ui, &shell, Control::Bluetooth, 500);
                for (i, target) in [4, 1, 5, 0].into_iter().enumerate() {
                    let now = 1000 + i as u64 * 40;
                    let (x, y) = grid_target(&ui, target, now);
                    ui.pointer(x, y, Phase::Move, &shell, now);
                    cpu.render(&mut pixels, &mut ui, &shell, now);
                    let mut frame = SceneFrame::new(&mut commands, now);
                    gpu.render(&mut frame, &mut ui, &shell, now, 4);
                    assert!(frame.commands().is_ok());
                }
                let (x, y) = grid_target(&ui, 2, 1180);
                ui.pointer(x, y, Phase::Up, &shell, 1180);
                cpu.render(&mut pixels, &mut ui, &shell, 1400);
            });
            assert_eq!(counts, allocations::Counts::default());
            assert_eq!(cpu.stats().backdrop_blurs, blurs);
            assert!(!ui.animating(1400));
            assert!(!ui.needs_frame(1401));
        }
    }
}
