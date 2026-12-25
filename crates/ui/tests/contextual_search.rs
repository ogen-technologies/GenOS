use gen_app_contract::{
    AppId, Text,
    communication::{Contact, Projection, Tab},
};
use gen_desktop::{
    Desktop,
    data::Field,
    orbit::Item,
    search::{Mode, SearchContext},
    widgets::{CAPACITY, Plan, Widget},
};
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_ui::{Action, Effect, Modal, Phase, Screen, UiState, layout, search_layout::LocalTarget};

fn fixture() -> (UiState, Shell) {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    (ui, shell)
}
fn query(ui: &mut UiState, text: &str, now: u64) {
    while !ui.query().as_str().is_empty() {
        ui.activate(Action::Erase, now);
    }
    for ch in text.chars() {
        ui.activate(Action::Character(ch), now);
    }
}
fn first_action(ui: &UiState, shell: &Shell, now: u64) -> Action {
    let r = ui.search_layout(now).result(0, ui.local_search_count());
    layout::hit_at(ui, shell, r.x + r.w / 2, r.y + 28, now).expect("visible result")
}
fn generation(effect: Option<Effect>) -> u64 {
    let Some(Effect::Communication(request)) = effect else {
        panic!("typed projection request");
    };
    request.generation
}
fn contacts() -> Projection {
    let mut projection = Projection::EMPTY;
    projection.available = true;
    for (index, item) in projection.contacts.iter_mut().enumerate() {
        *item = Some(Contact {
            id: index as u64 + 1,
            name: Text::literal("Élodie"),
            number: Text::new(&format!("061234000{index}")).unwrap(),
            favorite: false,
        });
    }
    projection
}

#[test]
fn each_context_starts_at_its_single_capsule_and_expands_directly_for_240_ms() {
    for screen in [Screen::Home, Screen::Applications, Screen::Widgets] {
        let mut ui = UiState::new();
        ui.navigate(screen, 0);
        let origin = ui.launcher_layout(1000).search;
        ui.open_search(1000);
        assert_eq!(ui.search_progress(1000), 0);
        assert_eq!(ui.search_layout(1000).field, origin);
        assert!((1..1024).contains(&ui.search_progress(1120)));
        assert_eq!(ui.radial_progress(1120), 0);
        assert_eq!(ui.search_progress(1240), 1024);
        let target = ui.search_layout(1240).field;
        if screen == Screen::Home {
            assert_eq!(target.y + target.h / 2, origin.y + origin.h / 2);
        } else {
            assert_eq!(target.y, 84);
        }
        ui.activate(Action::CloseSearch, 1120);
        let closing = ui.search_layout(1160).field;
        ui.open_search(1160);
        assert_eq!(
            ui.search_layout(1160).field,
            closing,
            "reversal must preserve the exact visible pose"
        );
    }
}

#[test]
fn current_folder_scope_never_falls_back_to_the_global_catalogue() {
    let (mut ui, shell) = fixture();
    let mut desktop = Desktop::new();
    let folder = desktop.group_favorite(AppId::Notes, "Travail").unwrap();
    let child = desktop.create_folder(Some(folder), "Écrire").unwrap();
    desktop
        .place_shortcut(Item::App(AppId::Camera), Some(child))
        .unwrap();
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let len = desktop.encode_preferences(&mut bytes, true, false);
    ui.restore_preferences(&bytes[..len]).unwrap();
    ui.navigate(Screen::Applications, 10);
    ui.activate(Action::Folder(folder), 20);
    ui.open_search(30);
    assert_eq!(
        ui.search_context(),
        SearchContext::Applications(Some(folder))
    );
    query(&mut ui, "camera", 40);
    assert_eq!(
        ui.local_search_count(),
        0,
        "a nested child is outside the current level"
    );
    assert!(!ui.can_submit_search());
    assert_eq!(ui.key(KeyCode::Enter, 50), None);
    query(&mut ui, "notes", 60);
    assert_eq!(ui.local_search_count(), 1);
    assert!(
        matches!(first_action(&ui, &shell, 60), Action::SearchSelection(s) if s.target == LocalTarget::Application(AppId::Notes))
    );
    query(&mut ui, "ecrire", 70);
    let action = first_action(&ui, &shell, 70);
    assert!(matches!(action, Action::SearchSelection(s) if s.target == LocalTarget::Folder(child)));
    ui.activate(action, 80);
    assert_eq!(ui.radial_level(), Some(child));
    assert!(!ui.search_visible());
}

#[test]
fn widget_tags_filter_all_placed_widgets_and_enter_completes_without_opening_an_editor() {
    let (mut ui, shell) = fixture();
    let mut plan = Plan {
        version: gen_desktop::widgets::VERSION,
        items: [None; CAPACITY],
    };
    for (index, slot) in plan.items.iter_mut().enumerate() {
        let mut widget = Widget::new(Field::Uptime, index as u8);
        widget.tags.add("session").unwrap();
        *slot = Some(widget);
    }
    ui.apply_widget_plan(plan).unwrap();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Widgets, 10);
    ui.open_search(20);
    query(&mut ui, "session", 30);
    assert_eq!(ui.local_search_count(), CAPACITY);
    assert!(ui.can_submit_search());
    let l = ui.search_layout(30);
    assert!(l.max_scroll(CAPACITY) > 0);
    let x = l.results.x + l.results.w / 2;
    let y = l.results.y + l.results.h - 16;
    ui.pointer(x, y, Phase::Down, &shell, 40);
    ui.pointer(x, l.results.y + 16, Phase::Up, &shell, 80);
    assert!(ui.search_scroll_offset() > 0);
    assert_eq!(ui.key(KeyCode::Enter, 90), None);
    assert_eq!(ui.query().as_str(), "session ");
    assert_eq!(ui.modal(), None);
    ui.key(KeyCode::Enter, 100);
    assert!(!ui.keyboard().visible());
    ui.activate(first_action(&ui, &shell, 110), 110);
    assert_eq!(ui.modal(), Some(Modal::WidgetEditor(Some(0))));
}

#[test]
fn widget_search_uses_explicit_tags_and_ignores_owner_names_and_unplaced_fields() {
    let (mut ui, shell) = fixture();
    let mut plan = Plan {
        version: gen_desktop::widgets::VERSION,
        items: [None; CAPACITY],
    };
    let mut widget = Widget::new(Field::NotePreview, 0);
    widget.tags.add("pro").unwrap();
    plan.items[0] = Some(widget);
    ui.apply_widget_plan(plan).unwrap();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Widgets, 10);
    ui.open_search(20);
    query(&mut ui, "notes", 30);
    assert_eq!(
        ui.local_search_count(),
        0,
        "owner names do not implicitly become user tags"
    );
    query(&mut ui, "pro", 35);
    assert_eq!(ui.local_search_count(), 1);
    query(&mut ui, "session", 40);
    assert_eq!(
        ui.local_search_count(),
        0,
        "unplaced fields are outside the widget scope"
    );
}

#[test]
fn contacts_are_bounded_and_stale_typed_selection_cannot_select_a_new_row() {
    let (mut ui, shell) = fixture();
    let request = generation(ui.activate(Action::Communication(Tab::Contacts), 10));
    assert!(ui.complete_communication(request, contacts()));
    ui.open_search(20);
    query(&mut ui, "elodie", 30);
    assert_eq!(ui.local_search_count(), 8);
    assert!(ui.can_submit_search());
    let old = first_action(&ui, &shell, 30);
    query(&mut ui, "0007", 40);
    assert_eq!(ui.local_search_count(), 1);
    assert_ne!(old, first_action(&ui, &shell, 40));
    ui.activate(old, 50);
    assert!(
        ui.search_active(),
        "obsolete results cannot dismiss the current search"
    );
    let request = generation(ui.activate(Action::CommunicationFavorite(8, true), 60));
    let mut revoked = contacts();
    revoked.contacts_error = Some(gen_app_contract::AppError::Denied);
    assert!(ui.complete_communication(request, revoked));
    assert_eq!(ui.local_search_count(), 0);
    assert!(!ui.can_submit_search());
}

#[test]
fn messages_searches_only_the_local_draft_and_context_switch_clears_assistant_query() {
    let (mut ui, shell) = fixture();
    let request = generation(ui.activate(Action::Communication(Tab::Messages), 10));
    let mut projection = contacts();
    projection.draft = Text::literal("Brouillon privé");
    projection.recipient = Text::literal("Alice");
    projection.history = Some(gen_app_contract::communication::HistoryPage::empty(
        gen_app_contract::communication::HistoryFilter::Messages,
    ));
    assert!(ui.complete_communication(request, projection));
    ui.open_search(20);
    query(&mut ui, "elodie", 30);
    assert_eq!(ui.local_search_count(), 0);
    query(&mut ui, "alice", 40);
    assert!(
        matches!(first_action(&ui, &shell, 40), Action::SearchSelection(s) if s.target == LocalTarget::Draft)
    );
    ui.activate(Action::SearchMode(Mode::Assistant), 50);
    let tabs = ui.launcher_layout(60);
    let contacts = tabs.communication_tab(0);
    assert!(ui.search_layout(60).results.y >= tabs.communication.y + tabs.communication.h);
    ui.pointer(
        contacts.x + contacts.w / 2,
        contacts.y + contacts.h / 2,
        Phase::Down,
        &shell,
        60,
    );
    ui.pointer(
        contacts.x + contacts.w / 2,
        contacts.y + contacts.h / 2,
        Phase::Up,
        &shell,
        61,
    );
    assert!(ui.query().as_str().is_empty());
    assert_eq!(ui.search_mode(), Mode::Simple);
    ui.open_search(70);
    assert_eq!(
        ui.search_context(),
        SearchContext::Communication(Tab::Contacts)
    );
    assert_eq!(ui.local_search_count(), 0);
}

#[test]
fn restored_search_requires_explicit_refocus_and_old_query_targets_do_not_reappear() {
    let (mut ui, shell) = fixture();
    ui.open_search(10);
    query(&mut ui, "notes", 20);
    ui.open(Modal::Controls, 30);
    ui.close(40);
    assert!(ui.search_active());
    assert!(!ui.keyboard().focused());
    ui.key(KeyCode::Character('x'), 41);
    assert_eq!(ui.query().as_str(), "notes");
    let l = ui.search_layout(50);
    ui.pointer(l.text.x, l.field.y + 30, Phase::Down, &shell, 50);
    ui.pointer(l.text.x, l.field.y + 30, Phase::Up, &shell, 60);
    assert!(ui.keyboard().focused());
    assert!(ui.keyboard().visible());
    ui.key(KeyCode::Character('é'), 70);
    assert_eq!(ui.query().as_str(), "énotes");
    ui.navigate(Screen::Widgets, 80);
    ui.open_search(90);
    assert!(ui.query().as_str().is_empty());
    assert_eq!(ui.search_context(), SearchContext::Widgets);
}

#[test]
fn escape_hides_the_keyboard_then_search_then_returns_to_the_folder_parent() {
    let (mut ui, _) = fixture();
    let mut desktop = Desktop::new();
    let folder = desktop.group_favorite(AppId::Notes, "Travail").unwrap();
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let len = desktop.encode_preferences(&mut bytes, true, false);
    ui.restore_preferences(&bytes[..len]).unwrap();
    ui.navigate(Screen::Applications, 10);
    ui.activate(Action::Folder(folder), 20);
    ui.open_search(30);
    query(&mut ui, "notes", 40);
    ui.key(KeyCode::Escape, 50);
    assert!(ui.search_active());
    assert!(!ui.keyboard().visible());
    ui.key(KeyCode::Escape, 60);
    assert!(!ui.search_visible());
    assert_eq!(ui.radial_level(), Some(folder));
    ui.key(KeyCode::Escape, 70);
    assert_eq!(ui.radial_level(), None);
}

#[test]
fn physical_keys_finish_search_closing_without_an_intermediate_frame() {
    for reduced in [false, true] {
        for code in [KeyCode::Escape, KeyCode::H] {
            let mut ui = UiState::new();
            let mut desktop = Desktop::new();
            let folder = desktop.group_favorite(AppId::Notes, "Travail").unwrap();
            let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
            let len = desktop.encode_preferences(&mut bytes, reduced, false);
            ui.restore_preferences(&bytes[..len]).unwrap();
            ui.navigate(Screen::Applications, 10);
            ui.activate(Action::Folder(folder), 20);
            ui.open_search(500);
            query(&mut ui, "notes", 600);
            ui.key(KeyCode::Escape, 800);
            assert!(!ui.keyboard().visible());
            assert!(ui.search_active());
            ui.key(KeyCode::Escape, 1000);
            ui.key(KeyCode::Character('x'), 1120);
            assert_eq!(ui.query().as_str(), "notes", "closing never accepts typing");
            ui.key(code, 1400);
            assert!(!ui.search_visible(), "input finalizes the expired fold");
            assert!(!ui.keyboard().focused());
            assert_eq!(ui.radial_level(), None);
            assert_eq!(
                ui.screen(),
                if code == KeyCode::H {
                    Screen::Home
                } else {
                    Screen::Applications
                },
                "the first key after closing reaches its restored owner"
            );
        }
    }
}
