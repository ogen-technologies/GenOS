#[path = "support/library.rs"]
mod support;
use gen_app_contract::AppId;
use gen_desktop::{Desktop, orbit::Item, preferences::MAX_BYTES};
use gen_ui::{Action, OrbitAction, Screen};
use support::*;
#[test]
fn category_picker_moves_an_app_once_and_group_creation_has_no_manual_entry() {
    let (shell, mut ui, cat) = fixture();
    let first = ui.library_placement(0, 400).unwrap().icon;
    hold(&mut ui, &shell, first, 400);
    ui.activate(Action::Orbit(OrbitAction::CategoryApps(cat)), 1000);
    frame(&mut ui, &shell, 1300);
    let (action, rect) = ui
        .orbit_targets()
        .find(|(a, _)| *a == OrbitAction::ToggleApp(AppId::Messages))
        .unwrap();
    tap(&mut ui, &shell, rect, 1400);
    assert_eq!(
        ui.desktop().orbit().section(Item::App(AppId::Messages)),
        Some(cat)
    );
    assert!(!ui.orbit_targets().any(|(a, _)| a == action));
    ui.close(1600);
    frame(&mut ui, &shell, 1900);
    ui.activate(Action::Orbit(OrbitAction::NewFolder), 2000);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.radial_level(), None);
}
#[test]
fn legacy_nested_groups_remain_readable_and_back_restores_parent() {
    let (shell, mut ui, _) = fixture();
    let mut d = Desktop::new();
    let root = d.group_favorite(AppId::Notes, "Travail").unwrap();
    let child = d.create_folder(Some(root), "Écrire").unwrap();
    d.place_shortcut(Item::App(AppId::Notes), Some(child))
        .unwrap();
    restore(&mut ui, &d);
    ui.activate(Action::Folder(root), 400);
    frame(&mut ui, &shell, 700);
    assert_eq!(ui.radial_level(), Some(root));
    ui.activate(Action::Folder(child), 800);
    assert_eq!(ui.radial_level(), Some(child));
    ui.close(1000);
    frame(&mut ui, &shell, 1300);
    assert_eq!(ui.radial_level(), Some(root));
    ui.close(1400);
    frame(&mut ui, &shell, 1700);
    assert_eq!(ui.radial_level(), None);
}
#[test]
fn group_rename_cancel_and_lock_preserve_committed_names_and_discard_keyboard() {
    let (shell, mut ui, cat) = fixture();
    let mut bytes = [0; MAX_BYTES];
    let n = ui.encode_preferences(&mut bytes);
    let mut d = Desktop::decode_preferences(&bytes[..n]).unwrap().0;
    let group = d.group_favorite(AppId::Notes, "Travail").unwrap();
    restore(&mut ui, &d);
    assert_eq!(ui.desktop().orbit().section(Item::Folder(group)), Some(cat));
    ui.activate(Action::Orbit(OrbitAction::Manage(group)), 500);
    ui.activate(Action::Orbit(OrbitAction::Rename), 800);
    ui.activate(Action::Character('!'), 1100);
    ui.clear_private_view(1200);
    ui.activate(Action::Orbit(OrbitAction::SaveName), 1300);
    frame(&mut ui, &shell, 1600);
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(ui.modal(), None);
    assert!(!ui.keyboard().visible());
    assert_eq!(
        ui.desktop().orbit().folder(group).unwrap().name.as_str(),
        "Travail"
    );
}
#[test]
fn category_search_keeps_input_and_empty_query_does_not_remove_content() {
    let (shell, mut ui, _) = fixture();
    let count = ui.library_item_count();
    ui.activate(Action::Search, 500);
    frame(&mut ui, &shell, 800);
    assert_eq!(ui.library_item_count(), count);
    assert_eq!(ui.query().as_str(), "");
    ui.activate(Action::Character('n'), 900);
    assert!(ui.search_active());
    ui.close(1000);
    frame(&mut ui, &shell, 1300);
    assert_eq!(ui.library_item_count(), count);
    assert_eq!(ui.radial_level(), None);
}
