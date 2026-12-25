use gen_desktop::{
    data::Field,
    widgets::{CAPACITY, Plan, Widget},
};
use gen_shell::Shell;
use gen_ui::{Action, CACHE_PIXELS, Modal, PIXELS, Phase, Renderer, Screen, UiState, layout};

#[inline(never)]
fn populated() -> (Box<UiState>, Box<Shell>) {
    let mut ui = Box::new(UiState::new());
    let mut items = [None; CAPACITY];
    for (i, item) in items.iter_mut().enumerate() {
        *item = Some(Widget::new(Field::Uptime, i as u8));
    }
    ui.apply_widget_plan(Plan { version: 1, items }).unwrap();
    ui.navigate(Screen::Widgets, 0);
    (ui, Box::new(Shell::new()))
}
fn fling(ui: &mut UiState, shell: &Shell) {
    ui.pointer(120, 570, Phase::Down, shell, 300);
    ui.pointer(122, 450, Phase::Move, shell, 360);
    ui.pointer(122, 450, Phase::Up, shell, 370);
}

#[test]
fn widgets_follow_the_finger_continuously_and_release_from_the_visible_position() {
    let (mut ui, shell) = populated();
    assert_eq!(
        ui.widget_scroll_max(),
        (CAPACITY.div_ceil(2) as i32 * layout::WIDGET_ROW_HEIGHT
            - (layout::WIDGET_ROW_HEIGHT - layout::WIDGET_HEIGHT)
            - layout::WIDGET_VIEWPORT.h)
            .max(0)
    );
    ui.pointer(120, 570, Phase::Down, &shell, 300);
    for (now, y, expected) in [(330, 533, 37), (360, 481, 89), (390, 435, 135)] {
        ui.pointer(121, y, Phase::Move, &shell, now);
        assert_eq!(ui.widget_scroll_offset(), expected);
        assert_eq!(ui.page_offset(now), 0);
    }
    ui.pointer(121, 435, Phase::Up, &shell, 400);
    assert_eq!(
        ui.widget_scroll_offset(),
        135,
        "release must not jump a row"
    );
    assert_eq!(ui.modal(), None);
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut previous = 135;
    for now in (420..=620).step_by(20) {
        renderer.render(&mut pixels, &mut ui, &shell, now);
        assert!((previous..=ui.widget_scroll_max()).contains(&ui.widget_scroll_offset()));
        previous = ui.widget_scroll_offset();
    }
    assert!(previous > 135);
}

#[test]
fn a_tap_stops_inertia_without_opening_the_card_and_the_next_tap_uses_its_new_position() {
    let (mut ui, shell) = populated();
    fling(&mut ui, &shell);
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 410);
    let stopped = ui.widget_scroll_offset();
    ui.pointer(120, 300, Phase::Down, &shell, 420);
    assert_eq!(ui.widget_scroll_offset(), stopped);
    ui.pointer(120, 300, Phase::Up, &shell, 430);
    renderer.render(&mut pixels, &mut ui, &shell, 650);
    assert_eq!(ui.widget_scroll_offset(), stopped);
    assert_eq!(ui.modal(), None);
    let expected = layout::hit(&ui, &shell, 120, 300);
    let Some(Action::EditWidget(index)) = expected else {
        panic!("visible card missing")
    };
    ui.pointer(120, 300, Phase::Down, &shell, 660);
    ui.pointer(120, 300, Phase::Up, &shell, 680);
    assert_eq!(ui.modal(), Some(Modal::WidgetEditor(Some(index))));
}

#[test]
fn only_real_content_scrolls_and_a_vertical_wobble_on_a_short_board_does_not_trap_navigation() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.navigate(Screen::Widgets, 0);
    assert_eq!(ui.widget_scroll_max(), 0);
    ui.pointer(350, 600, Phase::Down, &shell, 300);
    ui.pointer(348, 570, Phase::Move, &shell, 340);
    assert_eq!(ui.widget_scroll_offset(), 0);
    ui.pointer(110, 550, Phase::Move, &shell, 400);
    ui.pointer(110, 550, Phase::Up, &shell, 410);
    assert_eq!(ui.screen(), Screen::Home);
}

#[test]
fn vertical_capture_is_stable_and_coalesced_releases_cancel_and_reduced_motion_are_respected() {
    for (cancel, reduced) in [(false, false), (true, false), (false, true)] {
        let (mut ui, shell) = populated();
        if reduced {
            ui.activate(Action::ReducedMotion, 250);
        }
        ui.pointer(120, 570, Phase::Down, &shell, 300);
        ui.pointer(122, 530, Phase::Move, &shell, 330);
        ui.pointer(
            430,
            450,
            if cancel { Phase::Cancel } else { Phase::Up },
            &shell,
            360,
        );
        assert_eq!(ui.screen(), Screen::Widgets);
        assert_eq!(ui.page_offset(360), 0);
        assert_eq!(ui.modal(), None);
        let offset = ui.widget_scroll_offset();
        assert_eq!(offset, if cancel { 40 } else { 120 });
        let mut cache = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        Renderer::new(&mut cache)
            .unwrap()
            .render(&mut pixels, &mut ui, &shell, 600);
        if cancel || reduced {
            assert_eq!(ui.widget_scroll_offset(), offset);
        }
    }
    let (mut ui, shell) = populated();
    ui.pointer(120, 570, Phase::Down, &shell, 300);
    ui.pointer(120, 420, Phase::Up, &shell, 400);
    assert_eq!(ui.widget_scroll_offset(), 150);
    assert_eq!(ui.modal(), None);
}

#[test]
fn scrolling_clips_cards_below_the_fixed_heading_and_updates_hit_and_drop_geometry() {
    let (mut ui, shell) = populated();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS + 1];
    pixels[PIXELS] = 0xdeadbeef;
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 280);
    let fixed = pixels[..layout::WIDGET_VIEWPORT.y as usize * 480].to_vec();
    ui.pointer(120, 570, Phase::Down, &shell, 300);
    ui.pointer(120, 470, Phase::Move, &shell, 360);
    renderer.render(&mut pixels, &mut ui, &shell, 360);
    assert_eq!(fixed, pixels[..fixed.len()]);
    assert_eq!(pixels[PIXELS], 0xdeadbeef);
    assert_eq!(
        layout::hit(&ui, &shell, 120, layout::WIDGET_VIEWPORT.y - 1),
        None
    );
    assert_eq!(
        layout::hit(&ui, &shell, 120, 300),
        Some(Action::EditWidget(2))
    );
    assert_eq!(layout::widget_cell_at(&ui, 120, 300), Some(9));
    assert_eq!(
        layout::widget_cell_at(
            &ui,
            120,
            layout::WIDGET_VIEWPORT.y + layout::WIDGET_VIEWPORT.h
        ),
        None
    );
    assert_eq!(
        layout::hit(&ui, &shell, 380, 106),
        None,
        "adding is available only in the editing toolbar, never in normal mode"
    );
    assert_eq!(renderer.stats().backdrop_blurs, 1);
}

#[test]
fn changing_the_board_or_opening_an_overlay_stops_motion_and_clamps_to_existing_content() {
    let (mut ui, shell) = populated();
    fling(&mut ui, &shell);
    let at_open = ui.widget_scroll_offset();
    ui.open(Modal::Controls, 400);
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 700);
    assert_eq!(ui.widget_scroll_offset(), at_open);
    let mut items = [None; CAPACITY];
    items[0] = Some(Widget::new(Field::Uptime, 0));
    ui.apply_widget_plan(Plan { version: 1, items }).unwrap();
    assert_eq!(ui.widget_scroll_offset(), 0);
    assert_eq!(ui.widget_scroll_max(), 0);
}

#[test]
fn reversing_at_a_boundary_moves_immediately_without_invisible_overscroll() {
    let (mut ui, shell) = populated();
    ui.pointer(120, 600, Phase::Down, &shell, 300);
    ui.pointer(120, 0, Phase::Move, &shell, 360);
    let end = ui.widget_scroll_max();
    assert_eq!(ui.widget_scroll_offset(), end);
    ui.pointer(120, 20, Phase::Move, &shell, 380);
    assert_eq!(ui.widget_scroll_offset(), end - 20);
    ui.pointer(120, 780, Phase::Move, &shell, 400);
    assert_eq!(ui.widget_scroll_offset(), 0);
    ui.pointer(120, 760, Phase::Move, &shell, 420);
    assert_eq!(ui.widget_scroll_offset(), 20);
    assert_eq!(ui.modal(), None);
}

#[test]
fn held_widget_autoscrolls_the_edit_projection_and_cancellation_restores_the_original_board() {
    for cancel in [false, true] {
        let (mut ui, shell) = populated();
        let audit = shell.policy().audit().len();
        let before = ui.desktop().widgets().plan();
        let original_max = ui.widget_scroll_max();
        let mut cache = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        ui.pointer(120, 260, Phase::Down, &shell, 300);
        renderer.render(&mut pixels, &mut ui, &shell, 760);
        let edge = layout::WIDGET_VIEWPORT.y + layout::WIDGET_VIEWPORT.h - 10;
        ui.pointer(120, edge, Phase::Move, &shell, 800);
        // Pinned moves can push neighbours further down. During capture only,
        // two additional rows remain reachable, within the fixed board capacity.
        // Compare against the composed destinations after the neighbour motion,
        // not the unchanged persistent board or a compact item-count estimate.
        let l = ui.launcher_layout(1200);
        let viewport = l.widgets_viewport();
        let bottom = (0..CAPACITY)
            .filter_map(|i| ui.widget_rect(i, 1200))
            .map(|r| r.y + r.h + ui.widget_scroll_offset())
            .max()
            .unwrap();
        let content = (bottom - viewport.y - viewport.h).max(0);
        let capacity =
            (gen_desktop::widgets::CELLS as i32 / 4 * l.widget_step() - 12 - viewport.h).max(0);
        assert_eq!(
            ui.widget_scroll_max(),
            (content + 2 * l.widget_step()).min(capacity)
        );
        for now in (800..=2304).step_by(16) {
            renderer.render(&mut pixels, &mut ui, &shell, now);
        }
        assert!(ui.widget_scroll_offset() > 200);
        ui.pointer(
            120,
            edge,
            if cancel { Phase::Cancel } else { Phase::Up },
            &shell,
            2320,
        );
        if cancel {
            assert_eq!(ui.desktop().widgets().plan(), before);
            assert_eq!(ui.widget_scroll_offset(), 0);
            assert_eq!(ui.widget_scroll_max(), original_max);
        } else {
            assert!(ui.desktop().widgets().items()[0].unwrap().cell >= 6);
            assert!(ui.widget_scroll_offset() <= ui.widget_scroll_max());
        }
        assert_eq!(shell.policy().audit().len(), audit);
    }
}
