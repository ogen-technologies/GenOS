use gen_desktop::{
    Handedness,
    data::Field,
    widgets::{Board, CAPACITY, Plan, VERSION, Widget},
};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, Phase, Screen, UiState, gpu_scene::SceneRenderer, layout};

fn frame(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut f = SceneFrame::new(&mut arena, now);
    SceneRenderer::default().render(&mut f, ui, shell, now, 4);
    assert!(f.commands().is_ok());
    SceneRenderer::submitted(ui, now);
}
fn fixture(hand: Handedness) -> (Box<UiState>, Shell) {
    let shell = Shell::new();
    let mut ui = Box::new(UiState::new());
    let plan = Plan {
        version: VERSION,
        items: core::array::from_fn(|i| Some(Widget::new(Field::Uptime, i as u8))),
    };
    ui.apply_widget_plan(plan).unwrap();
    ui.activate(Action::Handedness(hand), 0);
    ui.navigate(Screen::Widgets, 0);
    frame(&mut ui, &shell, 500);
    let vp = ui.launcher_layout(600).widgets_viewport();
    let (x, y) = (vp.x + vp.w / 2, vp.y + vp.h - 20);
    ui.pointer(x, y, Phase::Down, &shell, 600);
    frame(&mut ui, &shell, 1050);
    ui.pointer(x, y, Phase::Up, &shell, 1070);
    frame(&mut ui, &shell, 1400);
    assert!(ui.editing());
    (ui, shell)
}
#[test]
fn corner_resizes_live_pushes_neighbors_and_commits_only_the_exact_drop() {
    for hand in Handedness::ALL {
        let (mut ui, shell) = fixture(hand);
        let slot = if hand.mirrored() { 3 } else { 0 };
        let original = ui.desktop().widgets().plan();
        let r = ui.widget_rect(slot, 1500).unwrap();
        let handle = ui.widget_resize_handle(slot, 1500).unwrap();
        assert_eq!(handle, layout::widgets::resize(r));
        let (x, y) = (handle.x + 22, handle.y + 22);
        assert_eq!(
            layout::hit_at(&ui, &shell, x, y, 1500),
            Some(Action::ResizeWidget(slot))
        );
        let step = ui.launcher_layout(1500).widget_step();
        ui.pointer(x, y, Phase::Down, &shell, 1500);
        ui.pointer(x + step, y + step, Phase::Move, &shell, 1540);
        let live = ui.widget_rect(slot, 1540).unwrap();
        assert_eq!((live.w, live.h), (r.w + step, r.h + step));
        assert_eq!(
            ui.desktop().widgets().plan(),
            original,
            "preview is transactional"
        );
        frame(&mut ui, &shell, 1540);
        let neighbor = (slot + 1) % CAPACITY;
        let from = ui.widget_rect(neighbor, 1540).unwrap();
        frame(&mut ui, &shell, 1620);
        let middle = ui.widget_rect(neighbor, 1620).unwrap();
        ui.pointer(x + step, y + step, Phase::Up, &shell, 1621);
        let committed = ui.desktop().widgets().plan();
        let w = committed.items[slot].unwrap();
        assert_eq!((w.span, w.height), (2, 2));
        assert!(
            committed
                .items
                .iter()
                .enumerate()
                .any(|(i, w)| i != slot && *w != original.items[i])
        );
        Board::new().apply(committed).unwrap();
        assert_eq!(
            ui.widget_rect(slot, 1621).unwrap(),
            live,
            "release starts at the displayed size"
        );
        frame(&mut ui, &shell, 1801);
        assert_ne!(from, ui.widget_rect(neighbor, 1801).unwrap());
        assert_ne!(middle, ui.widget_rect(neighbor, 1801).unwrap());
        assert_eq!(ui.modal(), None);
    }
}
#[test]
fn resizing_cancel_and_lock_do_not_commit_and_handles_exist_only_in_editing() {
    for lock in [false, true] {
        let (mut ui, shell) = fixture(Handedness::Right);
        let original = ui.desktop().widgets().plan();
        let h = ui.widget_resize_handle(0, 1500).unwrap();
        let (x, y) = (h.x + 22, h.y + 22);
        ui.pointer(x, y, Phase::Down, &shell, 1500);
        ui.pointer(x + 100, y + 100, Phase::Move, &shell, 1540);
        if lock {
            ui.clear_private_view(1550);
        }
        ui.pointer(
            x + 100,
            y + 100,
            if lock { Phase::Up } else { Phase::Cancel },
            &shell,
            1560,
        );
        frame(&mut ui, &shell, 1900);
        assert_eq!(ui.desktop().widgets().plan(), original);
        if lock {
            assert!(ui.widget_resize_handle(0, 1900).is_none());
        } else {
            ui.activate(Action::Orbit(gen_ui::OrbitAction::Done), 2000);
            assert!(ui.widget_resize_handle(0, 2000).is_none());
        }
    }
}
#[test]
fn a_held_move_extends_the_canvas_beyond_existing_rows_and_commits_the_destination() {
    let (mut ui, shell) = fixture(Handedness::Right);
    let original = ui.desktop().widgets().plan();
    let r = ui.widget_rect(0, 1500).unwrap();
    let vp = ui.launcher_layout(1500).widgets_viewport();
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    let target = vp.y + vp.h - 5;
    ui.pointer(x, y, Phase::Down, &shell, 1500);
    ui.pointer(x, target, Phase::Move, &shell, 1540);
    for now in (1540..4100).step_by(32) {
        frame(&mut ui, &shell, now);
    }
    assert!(
        ui.widget_scroll_offset() > 500,
        "empty rows remain reachable during the drag"
    );
    assert_eq!(ui.desktop().widgets().plan(), original);
    ui.pointer(x, target, Phase::Up, &shell, 4120);
    let plan = ui.desktop().widgets().plan();
    assert!(plan.items[0].unwrap().cell >= 24);
    assert_eq!(plan.items.iter().flatten().count(), CAPACITY);
    Board::new().apply(plan).unwrap();
}
#[test]
fn resizing_a_stack_updates_all_its_members_with_one_visible_handle() {
    let (mut ui, shell) = fixture(Handedness::Right);
    let plan = ui.desktop().widgets().grouped(0, 1).unwrap();
    ui.apply_widget_plan(plan).unwrap();
    frame(&mut ui, &shell, 1500);
    let h = ui.widget_resize_handle(0, 1500).unwrap();
    assert!(ui.widget_resize_handle(1, 1500).is_none());
    let (x, y) = (h.x + h.w / 2, h.y + h.h / 2);
    let step = ui.launcher_layout(1500).widget_step();
    ui.pointer(x, y, Phase::Down, &shell, 1600);
    ui.pointer(x + step, y + step, Phase::Move, &shell, 1640);
    ui.pointer(x + step, y + step, Phase::Up, &shell, 1680);
    for slot in [0, 1] {
        let w = ui.desktop().widgets().items()[slot].unwrap();
        assert_eq!((w.span, w.height), (2, 2));
        assert_eq!(w.field, plan.items[slot].unwrap().field);
    }
    assert_eq!(ui.desktop().widgets().plan().members(0).count(), 2);
}
