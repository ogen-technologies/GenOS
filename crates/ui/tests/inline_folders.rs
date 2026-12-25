//! Groups now overlay the unchanged catalogue; old persisted nesting stays readable.
#[path = "support/library.rs"]
mod support;
use gen_app_contract::AppId;
use gen_desktop::{Desktop, orbit::Item, preferences::MAX_BYTES};
use gen_ui::{Action, Phase, Screen, UiState, library_layout};
use support::*;
fn grouped() -> (
    Box<gen_shell::Shell>,
    Box<UiState>,
    gen_desktop::orbit::FolderId,
) {
    let (shell, mut ui, cat) = fixture();
    let mut bytes = [0; MAX_BYTES];
    let n = ui.encode_preferences(&mut bytes);
    let mut d = Desktop::decode_preferences(&bytes[..n]).unwrap().0;
    let first = Item::App(AppId::Notes);
    let group = d.group_favorite(AppId::Notes, "Création").unwrap();
    for id in [
        AppId::Camera,
        AppId::Settings,
        AppId::Atlas,
        AppId([80; 32]),
        AppId([81; 32]),
        AppId([82; 32]),
        AppId([83; 32]),
        AppId([84; 32]),
        AppId([85; 32]),
        AppId([86; 32]),
        AppId([87; 32]),
    ] {
        d.place_shortcut(Item::App(id), Some(group)).unwrap();
    }
    assert_eq!(d.orbit().section(Item::Folder(group)), Some(cat));
    assert_eq!(d.orbit().parent(first), Some(Some(group)));
    restore(&mut ui, &d);
    frame(&mut ui, &shell, 400);
    (shell, ui, group)
}
#[test]
fn opening_centered_group_preserves_the_library_and_supports_two_pages() {
    let (shell, mut ui, group) = grouped();
    let count = ui.library_item_count();
    let before = ui.library_placement(0, 450).unwrap();
    ui.activate(Action::Folder(group), 500);
    frame(&mut ui, &shell, 800);
    assert_eq!(ui.radial_level(), Some(group));
    assert_eq!(ui.library_item_count(), count);
    assert_eq!(ui.library_placement(0, 800).unwrap().icon, before.icon);
    let panel = library_layout::group_panel(ui.launcher_layout(800));
    let y = panel.y + panel.h / 2;
    ui.pointer(panel.x + panel.w - 30, y, Phase::Down, &shell, 900);
    ui.pointer(panel.x + 40, y, Phase::Move, &shell, 950);
    ui.pointer(panel.x + 40, y, Phase::Up, &shell, 980);
    frame(&mut ui, &shell, 1250);
    let tenth = ui.desktop().orbit().children(Some(group)).unwrap()[9].unwrap();
    let result = tap(&mut ui, &shell, library_layout::group_item(panel, 0), 1300);
    assert!(
        matches!((tenth,result),(Item::App(id),Some(gen_ui::Effect::Task(gen_app_contract::tasks::TaskIntent::Open{app,..}))) if id==app)
    );
}
#[test]
fn search_cancel_and_privacy_preserve_or_clear_group_context_deliberately() {
    let (shell, mut ui, group) = grouped();
    ui.activate(Action::Folder(group), 500);
    ui.activate(Action::Search, 800);
    assert_eq!(ui.radial_level(), Some(group));
    ui.close(1100);
    frame(&mut ui, &shell, 1400);
    assert_eq!(ui.radial_level(), Some(group));
    ui.clear_private_view(1500);
    assert_eq!(ui.radial_level(), None);
    assert_eq!(ui.screen(), Screen::Home);
    assert!(!ui.query_active());
}
#[test]
fn outside_tap_dismisses_without_launching_underlying_apps_and_cancel_never_turns_a_page() {
    let (shell, mut ui, group) = grouped();
    ui.activate(Action::Folder(group), 500);
    frame(&mut ui, &shell, 800);
    let panel = library_layout::group_panel(ui.launcher_layout(800));
    let y = panel.y + 100;
    ui.pointer(400, y, Phase::Down, &shell, 900);
    ui.pointer(80, y, Phase::Move, &shell, 940);
    ui.pointer(80, y, Phase::Cancel, &shell, 960);
    frame(&mut ui, &shell, 1200);
    assert_eq!(ui.radial_level(), Some(group));
    assert_eq!(ui.open_task_count(), 0);
    assert_eq!(
        tap(&mut ui, &shell, gen_ui::Rect::new(0, 0, 20, 20), 1300),
        None
    );
    assert_eq!(ui.radial_level(), None);
    assert_eq!(ui.open_task_count(), 0);
}
