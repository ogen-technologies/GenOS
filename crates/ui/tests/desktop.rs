use gen_desktop::{
    catalog::{AppId, Control},
    data::Field,
};
use gen_shell::Shell;
use gen_ui::{Action, AppMenuAction, Effect, Modal, Phase, Screen, UiState};
fn tap(ui: &mut UiState, shell: &Shell, x: i32, y: i32, now: u64) -> Option<Effect> {
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 1)
}
fn swipe(ui: &mut UiState, shell: &Shell, from: (i32, i32), to: (i32, i32), now: u64) {
    ui.pointer(from.0, from.1, Phase::Down, shell, now);
    ui.pointer(to.0, to.1, Phase::Move, shell, now + 60);
    ui.pointer(to.0, to.1, Phase::Up, shell, now + 100);
}
#[test]
fn three_pages_have_home_in_the_middle_and_no_wraparound() {
    let s = Shell::new();
    let mut u = UiState::new();
    swipe(&mut u, &s, (400, 600), (80, 600), 0);
    assert_eq!(u.screen(), Screen::Applications);
    swipe(&mut u, &s, (400, 600), (80, 600), 500);
    assert_eq!(u.screen(), Screen::Applications);
    swipe(&mut u, &s, (80, 600), (400, 600), 1000);
    assert_eq!(u.screen(), Screen::Home);
    swipe(&mut u, &s, (80, 600), (400, 600), 1500);
    assert_eq!(u.screen(), Screen::Widgets);
    swipe(&mut u, &s, (80, 600), (400, 600), 2000);
    assert_eq!(u.screen(), Screen::Widgets);
}
#[test]
fn control_long_drag_pins_and_stationary_header_hold_unpins_without_toggling_security() {
    let s = Shell::new();
    let mut u = UiState::new();
    let audit = s.policy().audit().len();
    swipe(&mut u, &s, (120, 30), (120, 180), 0);
    assert_eq!(u.modal(), Some(Modal::Controls));
    let r = u.control_rect(Control::Bluetooth, 500);
    u.pointer(r.x + 34, r.y + 34, Phase::Down, &s, 500);
    u.pointer(r.x + 34, r.y + 34, Phase::Move, &s, 960);
    let target = u.controls_layout(1000).favorite_slot(4);
    let (x, y) = (target.x + target.w / 2, target.y + target.h / 2);
    u.pointer(x, y, Phase::Move, &s, 1000);
    assert_eq!(u.pointer(x, y, Phase::Up, &s, 1100), None);
    assert_eq!(u.desktop().shortcuts()[4], Some(Control::Bluetooth));
    assert!(u.desktop().pool(0).is_some());
    let r = gen_ui::layout::shortcut(&u, 4, 1200);
    u.pointer(r.x + 34, r.y + 34, Phase::Down, &s, 1200);
    assert_eq!(u.pointer(r.x + 34, r.y + 34, Phase::Up, &s, 1700), None);
    assert_eq!(u.desktop().shortcuts()[4], None);
    assert_eq!(s.policy().audit().len(), audit);
}
#[test]
fn canceled_drag_and_short_swipe_do_not_pin_or_launch() {
    let s = Shell::new();
    let mut u = UiState::new();
    let initial = *u.desktop().shortcuts();
    u.open(Modal::Controls, 0);
    let r = u.control_rect(Control::Bluetooth, 300);
    u.pointer(r.x + 34, r.y + 34, Phase::Down, &s, 300);
    u.pointer(r.x + 34, r.y + 34, Phase::Move, &s, 760);
    let target = u.controls_layout(800).favorite_slot(4);
    let (x, y) = (target.x + target.w / 2, target.y + target.h / 2);
    u.pointer(x, y, Phase::Move, &s, 800);
    u.pointer(0, 0, Phase::Cancel, &s, 810);
    assert_eq!(u.pointer(x, y, Phase::Up, &s, 820), None);
    assert_eq!(*u.desktop().shortcuts(), initial);
    u.navigate(Screen::Home, 1000);
    swipe(&mut u, &s, (240, 384), (270, 384), 1500);
    assert_eq!(u.modal(), None);
    assert_eq!(u.screen(), Screen::Home);
}
#[test]
fn search_and_explicit_edit_mode_preserve_favorite_actions() {
    let s = Shell::new();
    let mut u = UiState::new();
    u.sync_applications(&s);
    tap(&mut u, &s, 240, 384, 0);
    assert!(u.animating(100));
    tap(&mut u, &s, 240, 384, 400);
    assert!(u.query_active());
    u.activate(Action::Character('n'), 800);
    u.activate(Action::Character('é'), 801);
    u.activate(Action::Erase, 802);
    assert_eq!(u.query().as_str(), "n");
    u.navigate(Screen::Applications, 1000);
    let r = gen_ui::layout::app_grid(0);
    u.pointer(r.x + 30, r.y + 30, Phase::Down, &s, 1400);
    assert_eq!(u.pointer(r.x + 30, r.y + 30, Phase::Up, &s, 1900), None);
    assert!(u.editing());
    assert_eq!(u.modal(), None, "entering edit mode consumes the release");
    let r = (0..u.library_item_count())
        .filter_map(|i| u.library_placement(i, 2100))
        .find(|p| p.item == gen_desktop::orbit::Item::App(AppId::Settings))
        .unwrap()
        .icon;
    tap(&mut u, &s, r.x + r.w / 2, r.y + r.h / 2, 2100);
    assert_eq!(u.modal(), Some(Modal::AppMenu(AppId::Settings)));
    let menu = u.app_menu_layout().unwrap();
    assert!(
        !(0..menu.count).any(|i| matches!(
            u.app_menu_action(i),
            Some(AppMenuAction::Favorite | AppMenuAction::Folder)
        )),
        "manual favorites and folder creation are retired"
    );
}
#[test]
fn widget_long_drag_moves_layout_without_changing_data_consent() {
    let s = Shell::new();
    let mut u = UiState::new();
    u.navigate(Screen::Widgets, 0);
    let original = u.desktop().widgets().plan();
    let expected = u.desktop().widgets().placement(0, 1).unwrap();
    u.pointer(120, 260, Phase::Down, &s, 300);
    u.pointer(120, 260, Phase::Move, &s, 760);
    assert!(u.editing());
    let cells = gen_ui::layout::widgets::cells(&original);
    let destination = u
        .launcher_layout(800)
        .widget(cells[1], 1, u.widget_scroll_offset());
    let (x, y) = (
        destination.x + destination.w / 2,
        destination.y + destination.h / 2,
    );
    u.pointer(x, y, Phase::Move, &s, 800);
    assert_eq!(
        u.desktop().widgets().plan(),
        original,
        "preview never mutates saved slots"
    );
    u.pointer(x, y, Phase::Up, &s, 850);
    assert_eq!(u.desktop().widgets().plan(), expected);
    assert!(
        u.modal().is_none(),
        "the initial hold never opens an editor"
    );
    u.activate(Action::AddWidget(Field::NotePreview), 1000);
    assert!(!s.widget_shared(Field::NotePreview));
}

#[test]
fn swipe_release_continues_from_the_dragged_position_without_jumping_back() {
    use gen_ui::{CACHE_PIXELS, PIXELS, Renderer};
    let s = Shell::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    for (start, end) in [(420, 100), (475, 0)] {
        let mut u = UiState::new();
        u.pointer(start, 600, Phase::Down, &s, 0);
        u.pointer(end, 600, Phase::Move, &s, 100);
        renderer.render(&mut pixels, &mut u, &s, 100);
        let before = pixels.clone();
        u.pointer(end, 600, Phase::Up, &s, 120);
        renderer.render(&mut pixels, &mut u, &s, 120);
        let changed = pixels[64 * 480..670 * 480]
            .iter()
            .zip(&before[64 * 480..670 * 480])
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            changed < 1000,
            "release must preserve page position, changed pixels: {changed}"
        );
    }
}
#[test]
fn inline_typing_never_blurs_the_home_background() {
    use gen_ui::{CACHE_PIXELS, PIXELS, Renderer};
    let s = Shell::new();
    let mut u = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    u.open_search(0);
    renderer.render(&mut pixels, &mut u, &s, 300);
    let blurs = renderer.stats().backdrop_blurs;
    for (i, c) in "notes".chars().enumerate() {
        u.activate(Action::Character(c), 310 + i as u64);
        renderer.render(&mut pixels, &mut u, &s, 320 + i as u64);
    }
    assert_eq!(renderer.stats().backdrop_blurs, blurs);
}

#[test]
fn virtual_keyboard_edits_text_without_changing_permissions() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open_search(0);
    let count = shell.policy().audit().len();
    tap(&mut ui, &shell, 355, 689, 300);
    assert_eq!(ui.query().as_str(), "n");
    tap(&mut ui, &shell, 240, 752, 320);
    assert_eq!(ui.query().as_str(), "n ");
    tap(&mut ui, &shell, 442, 689, 340);
    assert_eq!(ui.query().as_str(), "n");
    assert_eq!(shell.policy().audit().len(), count);
}

#[test]
fn closing_radial_marks_the_settled_home_for_redraw() {
    use gen_ui::{CACHE_PIXELS, PIXELS, Renderer};
    let s = Shell::new();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.activate(Action::Radial, 0);
    renderer.render(&mut pixels, &mut ui, &s, 300);
    assert!(!ui.needs_frame(350));
    ui.close(400);
    assert!(
        ui.needs_frame(400),
        "folding favorites must not wait for the next second"
    );
}

#[test]
fn static_modal_backdrop_does_not_reblur_on_every_clock_tick() {
    use gen_ui::{CACHE_PIXELS, PIXELS, Renderer};
    let s = Shell::new();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.open_search(0);
    renderer.render(&mut pixels, &mut ui, &s, 300);
    let blurs = renderer.stats().backdrop_blurs;
    for now in [1000, 2000, 3000] {
        renderer.render(&mut pixels, &mut ui, &s, now);
    }
    assert_eq!(renderer.stats().backdrop_blurs, blurs);
}

#[test]
fn keyboard_cannot_change_hidden_permissions_or_launch_through_another_panel() {
    use gen_hal::KeyCode;
    let mut ui = UiState::new();
    ui.navigate(Screen::Privacy, 0);
    for modal in [
        Modal::Account,
        Modal::DataSharing,
        Modal::Preferences,
        Modal::Controls,
        Modal::WidgetEditor(None),
        Modal::AppMenu(AppId::Notes),
        Modal::Unavailable(AppId::Phone),
    ] {
        ui.navigate(
            if matches!(modal, Modal::AppMenu(_)) {
                Screen::Home
            } else {
                Screen::Privacy
            },
            900,
        );
        ui.open(modal, 1000);
        for code in [
            KeyCode::One,
            KeyCode::Two,
            KeyCode::Three,
            KeyCode::D,
            KeyCode::X,
            KeyCode::Space,
            KeyCode::P,
            KeyCode::R,
            KeyCode::T,
            KeyCode::Enter,
            KeyCode::Tab,
            KeyCode::Right,
            KeyCode::H,
            KeyCode::C,
            KeyCode::J,
        ] {
            assert_eq!(ui.key(code, 1300), None, "hidden key {code:?} in {modal:?}");
            assert_eq!(ui.modal(), Some(modal));
        }
    }
    ui.open_search(2000);
    for c in "notes".chars() {
        assert_eq!(ui.key(KeyCode::Character(c), 2300), None);
    }
    assert!(matches!(
        ui.key(KeyCode::Enter, 2300),
        Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open {
            app: AppId::Notes,
            ..
        }))
    ));
    ui.key(KeyCode::Escape, 2400);
    assert_eq!(ui.key(KeyCode::Enter, 2410), None);
    assert_eq!(ui.key(KeyCode::P, 2420), None);
    assert_eq!(ui.query().as_str(), "notes");
}

#[test]
fn permission_hotkeys_require_an_explicit_application_and_resource() {
    use gen_hal::KeyCode;
    let mut ui = UiState::new();
    for code in [
        KeyCode::One,
        KeyCode::X,
        KeyCode::P,
        KeyCode::R,
        KeyCode::Space,
    ] {
        assert_eq!(ui.key(code, 300), None);
        assert_eq!(ui.screen(), Screen::Home);
    }
    ui.key(KeyCode::C, 400);
    assert_eq!(ui.screen(), Screen::Privacy);
    assert_eq!(ui.key(KeyCode::One, 700), None);
    ui.activate(
        Action::InspectPermission(AppId::Notes, gen_policy::Resource::Microphone),
        800,
    );
    assert_eq!(
        ui.key(KeyCode::One, 1100),
        Some(Effect::AppRule {
            id: AppId::Notes,
            resource: gen_policy::Resource::Microphone,
            mode: gen_policy::Mode::Once,
            seconds: 60
        })
    );
}

#[test]
fn out_of_viewport_events_cancel_drag_without_panics_or_replaying_a_click() {
    let s = Shell::new();
    for (x, y) in [(i32::MIN, i32::MAX), (480, 30), (442, 800)] {
        let mut ui = UiState::new();
        let before = *ui.desktop().shortcuts();
        ui.open(Modal::Controls, 0);
        let r = ui.control_rect(Control::Bluetooth, 300);
        ui.pointer(r.x + 34, r.y + 34, Phase::Down, &s, 300);
        ui.pointer(r.x + 34, r.y + 34, Phase::Move, &s, 760);
        let target = ui.controls_layout(800).favorite_slot(4);
        let target = (target.x + target.w / 2, target.y + target.h / 2);
        ui.pointer(target.0, target.1, Phase::Move, &s, 800);
        ui.pointer(x, y, Phase::Move, &s, 810);
        assert_eq!(ui.pointer(target.0, target.1, Phase::Up, &s, 820), None);
        assert_eq!(*ui.desktop().shortcuts(), before);
        assert!(!ui.interacting());
    }
}

#[test]
fn brightness_changes_reuse_frost_and_timed_widget_values_still_expire() {
    use gen_desktop::data::{DataError, Value};
    use gen_ui::{CACHE_PIXELS, PIXELS, Rect, Renderer};
    let mut s = Shell::new();
    s.execute("unlock", 0, &mut String::new()).unwrap();
    s.widget_share(Field::NotePreview, true, 0).unwrap();
    s.publish_widget(
        gen_policy::App::Notes,
        b"GDS1\x03\x00\x00\x00\x01\x00\x00\x00secret",
        0,
    )
    .unwrap();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.activate(Action::AddWidget(Field::NotePreview), 0);
    ui.navigate(Screen::Widgets, 0);
    renderer.render(&mut pixels, &mut ui, &s, 300);
    assert!(
        matches!(s.widget_value(Field::NotePreview, 0), Ok(Value::Text(text)) if text.as_str() == "secret")
    );
    let widget = ui
        .desktop()
        .widgets()
        .items()
        .iter()
        .flatten()
        .find(|widget| widget.field == Field::NotePreview)
        .copied()
        .unwrap();
    let rect = ui
        .launcher_layout(300)
        .widget(widget.cell, widget.span, ui.widget_scroll_offset());
    let content = Rect::new(rect.x + 10, rect.y + 31, rect.w - 20, 23);
    let crop = |pixels: &[u32]| -> Vec<u32> {
        (content.y..content.y + content.h)
            .flat_map(|y| {
                let start = y as usize * gen_ui::WIDTH + content.x as usize;
                pixels[start..start + content.w as usize].iter().copied()
            })
            .collect()
    };
    let published = crop(&pixels);
    ui.open(Modal::Controls, 400);
    renderer.render(&mut pixels, &mut ui, &s, 700);
    let blurs = renderer.stats().backdrop_blurs;
    assert_eq!(
        blurs, 1,
        "Controls only borrows the prefiltered public wallpaper"
    );
    for level in [0, 50, 255] {
        ui.activate(Action::Brightness(level), 800);
        renderer.render(&mut pixels, &mut ui, &s, 800);
        assert_eq!(renderer.stats().backdrop_blurs, blurs);
        assert!((35..=100).contains(&ui.desktop().brightness()));
    }
    let before = pixels.clone();
    renderer.render(&mut pixels, &mut ui, &s, 1100);
    assert_eq!(
        s.widget_value(Field::NotePreview, 1),
        Err(DataError::Expired)
    );
    assert_eq!(renderer.stats().backdrop_blurs, blurs);
    assert_eq!(
        before, pixels,
        "a private publication never contributes to the Controls backdrop"
    );
    ui.close(1200);
    renderer.render(&mut pixels, &mut ui, &s, 1500);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.screen(), Screen::Widgets);
    assert_eq!(
        ui.launcher_layout(1500)
            .widget(widget.cell, widget.span, ui.widget_scroll_offset()),
        rect
    );
    assert_ne!(
        published,
        crop(&pixels),
        "returning to Widgets renders its expired content instead of retaining the published text"
    );
    assert_eq!(renderer.stats().backdrop_blurs, blurs);
}
