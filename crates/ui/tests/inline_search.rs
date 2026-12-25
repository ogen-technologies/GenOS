use gen_desktop::search::{Mode, Response, SearchContext, Status};
use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_ui::{Action, Effect, Modal, Phase, Screen, UiState};

fn tap(ui: &mut UiState, shell: &Shell, x: i32, y: i32, now: u64) {
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 20);
}
fn answer(text: &str) -> Response {
    let mut value = gen_desktop::text::TextBuffer::new();
    for c in text.chars() {
        value.push(c);
    }
    Response::Answer(value)
}

#[test]
fn home_expands_from_its_actual_capsule_and_keeps_keyboard_clearance() {
    let origin = UiState::new().launcher_layout(0).search;
    for progress in 0..=1024 {
        let l = gen_ui::search_layout::SearchLayout::new(SearchContext::Home, origin, progress);
        let r = l.field;
        assert!((r.x + r.w / 2 - origin.x - origin.w / 2).abs() <= 1);
        assert!((r.y + r.h / 2 - origin.y - origin.h / 2).abs() <= 1);
        assert!(r.y + r.h < gen_ui::keyboard::layout::PANEL.y);
        assert!(r.contains(l.icon.x + l.icon.w / 2, l.icon.y + l.icon.h / 2));
    }
    let l = gen_ui::search_layout::SearchLayout::new(SearchContext::Home, origin, 1024);
    for count in 1..=3 {
        for i in 0..count {
            let r = l.result(i, count);
            assert!(r.y >= 200, "clock must remain unobstructed");
            assert!(r.y + r.h < l.field.y);
            assert!(l.results.contains(r.x + r.w / 2, r.y + 28));
        }
    }
}

#[test]
fn double_tap_stays_on_home_and_gpu_search_uses_no_modal_target_or_backdrop_blur() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    renderer.render(&mut SceneFrame::new(&mut arena, 1), &mut ui, &shell, 0, 4);
    let field = ui.launcher_layout(100).search;
    tap(
        &mut ui,
        &shell,
        field.x + field.w / 2,
        field.y + field.h / 2,
        100,
    );
    tap(
        &mut ui,
        &shell,
        field.x + field.w / 2,
        field.y + field.h / 2,
        180,
    );
    assert!(ui.search_active());
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(ui.modal(), None);
    for now in [200, 280, 400, 640, 700] {
        let mut frame = SceneFrame::new(&mut arena, 1);
        renderer.render(&mut frame, &mut ui, &shell, now, 4);
        assert!(frame.commands().unwrap().iter().all(|command| !matches!(
            command,
            Command::Blur { .. }
                | Command::Begin {
                    target: ImageId::SCENE,
                    ..
                }
        )));
    }
    ui.activate(Action::CloseSearch, 800);
    let from = ui.search_progress(800);
    assert!(from > 0);
    renderer.render(
        &mut SceneFrame::new(&mut arena, 1),
        &mut ui,
        &shell,
        1100,
        4,
    );
    assert!(!ui.search_visible());
    assert!(!ui.keyboard().focused());
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.screen(), Screen::Home);
}

#[test]
fn controls_restore_search_without_focus_and_field_drags_never_switch_pages() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.open_search(10);
    for c in "notes".chars() {
        ui.activate(Action::Character(c), 20);
    }
    let y = ui.search_layout(30).field.y + 30;
    ui.pointer(300, y, Phase::Down, &shell, 30);
    ui.pointer(80, y, Phase::Move, &shell, 60);
    ui.pointer(60, y, Phase::Up, &shell, 90);
    assert_eq!(ui.page_offset(90), 0);
    assert!(ui.search_active());
    ui.open(Modal::Controls, 100);
    assert!(!ui.search_active());
    assert!(!ui.keyboard().focused());
    ui.key(KeyCode::Character('x'), 110);
    ui.close(120);
    assert_eq!(ui.modal(), None);
    assert!(ui.search_active());
    assert_eq!(ui.query().as_str(), "notes");
    assert!(!ui.keyboard().focused());
    ui.activate(Action::FocusSearch(ui.search_layout(121).text.x), 121);
    assert!(ui.keyboard().focused());
    ui.navigate(Screen::Settings, 130);
    ui.close(140);
    assert!(ui.search_active());
    // A page swipe in the free space still exits search and releases the keyboard.
    ui.pointer(420, 150, Phase::Down, &shell, 200);
    ui.pointer(180, 150, Phase::Move, &shell, 240);
    ui.pointer(80, 150, Phase::Up, &shell, 280);
    assert_eq!(ui.screen(), Screen::Applications);
    assert!(!ui.keyboard().focused());
}

#[test]
fn simple_search_stays_local_and_future_replies_cannot_override_new_or_closed_queries() {
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.open_search(10);
    for c in "question".chars() {
        ui.activate(Action::Character(c), 20);
    }
    assert_eq!(ui.key(KeyCode::Enter, 30), None);
    ui.activate(Action::SearchMode(Mode::Assistant), 40);
    let Some(Effect::ExternalSearch(first)) = ui.key(KeyCode::Enter, 50) else {
        panic!("explicit request")
    };
    assert_eq!(ui.search_status(), Status::Pending);
    assert_eq!(ui.key(KeyCode::Enter, 51), None);
    ui.activate(Action::Character('s'), 60);
    assert!(!ui.complete_search(first, Ok(answer("Obsolete"))));
    let Some(Effect::ExternalSearch(current)) = ui.key(KeyCode::Enter, 70) else {
        panic!("new request")
    };
    assert_ne!(first, current);
    ui.open(Modal::Controls, 80);
    assert!(ui.complete_search(current, Ok(answer("Réponse"))));
    assert_eq!(ui.modal(), Some(Modal::Controls));
    assert!(!ui.keyboard().focused());
    ui.close(90);
    assert!(ui.search_active());
    assert_eq!(ui.search_status(), Status::Ready);
    ui.activate(Action::FocusSearch(ui.search_layout(91).text.x), 91);
    let Some(Effect::ExternalSearch(closed)) = ui.key(KeyCode::Enter, 100) else {
        panic!("explicit request")
    };
    ui.activate(Action::CloseSearch, 110);
    assert!(!ui.complete_search(closed, Ok(answer("Trop tard"))));
    assert!(!ui.search_visible());
    assert_eq!(ui.modal(), None);
}
