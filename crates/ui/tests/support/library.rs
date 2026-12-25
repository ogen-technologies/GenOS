#![allow(dead_code)]
use gen_app_contract::{AppId, AppManifest, Permissions, Text};
use gen_desktop::{
    Desktop,
    orbit::{CategoryId, Item},
    preferences::MAX_BYTES,
};
use gen_shell::Shell;
use gen_ui::{Action, Phase, Rect, Screen, UiState};
pub fn fixture() -> (Box<Shell>, Box<UiState>, CategoryId) {
    let mut shell = Box::new(Shell::new());
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    for i in 80..94 {
        shell
            .trusted_applications_mut()
            .activate_verified(
                AppId([i; 32]),
                [7; 32],
                AppManifest {
                    target: None,
                    bundle: Text::new(&format!("test.shelf.{i}")).unwrap(),
                    name: Text::new(&format!("App {i}")).unwrap(),
                    description: Text::EMPTY,
                    version: 1,
                    abi: 4,
                    data_schema: 1,
                    icon_color: 0x88ccbb,
                    permissions: Permissions::NONE,
                    fields: [None; gen_app_contract::FIELD_CAPACITY],
                    integration: None,
                },
                [i; 32],
                0,
            )
            .unwrap();
    }
    let mut desktop = Desktop::new();
    let apps: Vec<_> = shell.applications().records().map(|r| r.id).collect();
    desktop.reconcile_library(&apps);
    let cat = desktop.create_category(None, "Création").unwrap();
    for id in [
        AppId::Notes,
        AppId::Camera,
        AppId::Settings,
        AppId::Atlas,
        AppId([80; 32]),
        AppId([81; 32]),
        AppId([82; 32]),
    ] {
        desktop.place_in_category(id, cat).unwrap();
    }
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    restore(&mut ui, &desktop);
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Applications, 0);
    frame(&mut ui, &shell, 300);
    (shell, ui, cat)
}
pub fn restore(ui: &mut UiState, d: &Desktop) {
    let mut bytes = [0; MAX_BYTES];
    let n = d.encode_preferences(&mut bytes, false, false);
    ui.restore_preferences(&bytes[..n]).unwrap();
}
pub fn frame(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut commands = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut f = gen_graphics::SceneFrame::new(&mut commands, now);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut f, ui, shell, now, 4);
    assert!(f.commands().is_ok());
    gen_ui::gpu_scene::SceneRenderer::submitted(ui, now);
}
pub fn tap(ui: &mut UiState, shell: &Shell, r: Rect, now: u64) -> Option<gen_ui::Effect> {
    let (x, y) = center(r);
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 20)
}
pub fn center(r: Rect) -> (i32, i32) {
    (r.x + r.w / 2, r.y + r.h / 2)
}
pub fn item(ui: &UiState, id: Item, category: Option<CategoryId>, now: u64) -> Rect {
    (0..ui.library_item_count())
        .filter_map(|i| ui.library_placement(i, now))
        .find(|p| {
            p.item == id
                && p.category == category
                && p.icon.h != 36
                && p.icon.x >= ui.launcher_layout(now).content.x
        })
        .expect("visible fixture identity")
        .icon
}
pub fn hold(ui: &mut UiState, shell: &Shell, r: Rect, now: u64) {
    let (x, y) = center(r);
    ui.pointer(x, y, Phase::Down, shell, now);
    frame(ui, shell, now + 450);
    ui.pointer(x, y, Phase::Up, shell, now + 470);
    assert!(ui.editing());
}
