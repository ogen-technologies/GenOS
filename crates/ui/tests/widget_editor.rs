use gen_desktop::{
    Handedness,
    data::Field,
    widgets::{Accent, Presentation},
};
use gen_shell::Shell;
use gen_ui::{Action, Modal, Phase, Screen, UiState, layout};
use layout::widget_editor::EditorLayout;

#[test]
fn customization_uses_direct_choices_and_preserves_board_validation() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Widgets, 1);
    ui.activate(Action::EditWidget(0), 2);
    let l = EditorLayout::new(gen_ui::HEIGHT as i32, 1);
    for (row, index, count, action) in [
        (0, 2, 3, Action::SetWidgetAccent(Accent::Amber)),
        (1, 1, 2, Action::SetWidgetStyle(Presentation::Gauge)),
        (2, 2, 4, Action::SetWidgetSize(2, 2)),
    ] {
        let r = l.choice(row, index, count);
        let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
        assert_eq!(layout::hit_at(&ui, &shell, x, y, 10), Some(action));
        ui.pointer(x, y, Phase::Down, &shell, 10);
        ui.pointer(x, y, Phase::Up, &shell, 20);
    }
    let w = ui.desktop().widgets().items()[0].unwrap();
    assert_eq!(w.accent, Accent::Amber);
    assert_eq!(w.presentation, Presentation::Gauge);
    assert_eq!(
        w.span, 2,
        "the existing board repacks neighbors when there is room"
    );
    assert_eq!(
        ui.desktop().widgets().items()[1].unwrap().field,
        Field::Accesses
    );
    assert_eq!(ui.desktop().widgets().items()[1].unwrap().cell, 2);
    ui.activate(Action::SetWidgetSpan(0), 25);
    assert_eq!(ui.desktop().widgets().items()[0], Some(w));
    ui.activate(Action::EditWidget(1), 30);
    ui.activate(Action::RemoveWidget, 31);
    ui.activate(Action::EditWidget(0), 32);
    ui.activate(Action::SetWidgetSpan(2), 33);
    assert_eq!(ui.desktop().widgets().items()[0].unwrap().span, 2);
    let (x, y) = (l.done.x + 30, l.done.y + 26);
    assert_eq!(layout::hit_at(&ui, &shell, x, y, 34), Some(Action::Close));
    ui.pointer(x, y, Phase::Down, &shell, 40);
    ui.pointer(x, y, Phase::Up, &shell, 50);
    assert_eq!(ui.modal(), None);
}

#[test]
fn editor_targets_fit_compact_and_tall_canvases_without_overlaps() {
    for height in [800, 854, 1066, 1280] {
        for span in [1, 2] {
            let l = EditorLayout::new(height, span);
            assert!(l.panel.y >= layout::HEADER_HEIGHT);
            assert!(l.panel.y + l.panel.h <= height - 16);
            let mut targets = vec![l.close, l.preview, l.remove, l.done];
            for row in 0..3 {
                let count = if row == 0 { 3 } else { 2 };
                for index in 0..count {
                    targets.push(l.choice(row, index, count));
                }
            }
            for (index, r) in targets.iter().enumerate() {
                assert_eq!(r.intersection(l.panel), *r);
                assert!(r.w >= 44 && r.h >= 44);
                for other in &targets[..index] {
                    let overlap = r.intersection(*other);
                    assert!(overlap.w == 0 || overlap.h == 0);
                }
            }
        }
    }
}

#[test]
fn dashboard_edit_toolbar_preserves_cells_and_is_accessible_in_both_hands() {
    let shell = Shell::new();
    for hand in Handedness::ALL {
        let mut ui = UiState::new();
        ui.activate(Action::ReducedMotion, 0);
        ui.activate(Action::Handedness(hand), 0);
        ui.navigate(Screen::Widgets, 1);
        let before = ui.widget_rect(0, 300).unwrap();
        let l = ui.launcher_layout(300);
        let y = l.widgets_viewport().y + l.widgets_viewport().h - 15;
        ui.pointer(l.content.x + 5, y, Phase::Down, &shell, 400);
        ui.pointer(l.content.x + 5, y, Phase::Move, &shell, 900);
        ui.pointer(l.content.x + 5, y, Phase::Up, &shell, 920);
        assert!(ui.editing());
        assert_eq!(ui.widget_rect(0, 1000), Some(before));
        let add = ui.widget_add_rect(1000).unwrap();
        let done = ui.widget_done_rect(1000).unwrap();
        assert_eq!(add.y, done.y);
        assert_eq!(add.x + add.w + 8, done.x);
        assert!(add.y + add.h < l.widgets_viewport().y);
        assert_eq!(
            layout::hit_at(&ui, &shell, add.x + 22, add.y + 22, 1000),
            Some(Action::Open(Modal::WidgetEditor(None)))
        );
        assert_eq!(
            ui.desktop().widgets().items()[0].unwrap().field,
            Field::Uptime
        );
    }
}

#[test]
fn full_board_rejects_invalid_format_without_losing_or_replacing_any_widget() {
    use gen_desktop::widgets::{CAPACITY, Plan, Widget};
    let mut ui = UiState::new();
    let plan = Plan {
        version: 1,
        items: core::array::from_fn::<_, CAPACITY, _>(|i| {
            Some(Widget::new(Field::Uptime, i as u8))
        }),
    };
    ui.apply_widget_plan(plan).unwrap();
    ui.activate(Action::ReducedMotion, 0);
    ui.activate(Action::EditWidget(0), 1);
    let migrated = ui.desktop().widgets().plan();
    ui.activate(Action::SetWidgetSize(3, 2), 2);
    assert_eq!(ui.desktop().widgets().plan(), migrated);
}
