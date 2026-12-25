use gen_app_contract::{tasks::TaskIntent, *};
use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_ui::{
    Action, AppMenuAction, Effect, Modal, Phase, PrivacyPage, Rect, Screen, UiState, layout,
};

fn setup() -> (Shell, UiState) {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Applications, 0);
    (shell, ui)
}
fn frame(
    renderer: &mut gen_ui::gpu_scene::SceneRenderer,
    ui: &mut UiState,
    shell: &Shell,
    now: u64,
) -> Vec<Command> {
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut commands, now);
    renderer.render(&mut frame, ui, shell, now, 4);
    frame.commands().unwrap().to_vec()
}
fn settle(ui: &mut UiState, shell: &Shell, now: u64) {
    frame(&mut Default::default(), ui, shell, now);
}
fn point(r: Rect) -> (i32, i32) {
    (r.x + r.w / 2, r.y + r.h / 2)
}
fn tap(ui: &mut UiState, shell: &Shell, r: Rect, now: u64) -> Option<Effect> {
    let (x, y) = point(r);
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 20)
}
fn source(ui: &UiState, id: AppId, favorite: bool, now: u64) -> Rect {
    let item = gen_desktop::orbit::Item::App(id);
    if let Some(r) = ui.group_item_bounds(item, now) {
        return r;
    }
    if favorite {
        (0..6)
            .filter_map(|i| ui.favorite_placement(i, now))
            .find_map(|(candidate, icon)| (candidate == item).then_some(icon))
    } else {
        (0..ui.library_item_count())
            .filter_map(|i| ui.library_placement(i, now))
            .find_map(|p| (p.item == item).then_some(p.icon))
    }
    .expect("identity is present in its launcher projection")
}
fn enter_edit(ui: &mut UiState, shell: &Shell, r: Rect, now: u64) {
    let (x, y) = point(r);
    ui.pointer(x, y, Phase::Down, shell, now);
    settle(ui, shell, now + 460);
    assert!(ui.editing(), "holding Apps enters editing");
    assert_eq!(ui.modal(), None, "a hold does not also open actions");
    assert_eq!(ui.pointer(x, y, Phase::Up, shell, now + 480), None);
}
fn actions(ui: &mut UiState, shell: &Shell, id: AppId, favorite: bool, now: u64) -> Rect {
    if !ui.editing() {
        let icon = source(ui, id, favorite, now);
        enter_edit(ui, shell, icon, now);
    }
    let icon = source(ui, id, favorite, now + 500);
    assert_eq!(tap(ui, shell, icon, now + 500), None);
    assert_eq!(ui.modal(), Some(Modal::AppMenu(id)));
    settle(ui, shell, now + 720);
    icon
}

#[test]
fn holding_enters_editing_then_tapping_opens_local_actions_and_returns_to_the_launcher() {
    let (shell, mut ui) = setup();
    let original = ui.desktop().favorite(AppId::Notes);
    let icon = actions(&mut ui, &shell, AppId::Notes, false, 500);
    let menu = ui.app_menu_layout().unwrap();
    assert_eq!(menu.icon, icon);
    assert!(menu.below);
    assert_eq!(menu.count, 2);
    assert_eq!(ui.desktop().favorite(AppId::Notes), original);
    assert_eq!(ui.open_task_count(), 0);
    assert_eq!(ui.app_menu_action(1), Some(AppMenuAction::Privacy));
    assert_eq!(ui.app_menu_action(2), None);
    assert!(!ui.app_menu_enabled(AppMenuAction::Favorite));
    ui.close(1300);
    settle(&mut ui, &shell, 1600);
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(
        ui.desktop().favorite(AppId::Notes),
        original,
        "legacy aliases remain readable but have no visible menu entry"
    );

    actions(&mut ui, &shell, AppId::Notes, false, 1700);
    let row = ui.app_menu_layout().unwrap().row(1).unwrap();
    assert_eq!(tap(&mut ui, &shell, row, 2500), None);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Notes));
    ui.close(2800);
    settle(&mut ui, &shell, 3100);
    ui.close(3200);
    settle(&mut ui, &shell, 3500);
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(
        ui.modal(),
        None,
        "a transient menu never becomes a return destination"
    );
}

#[test]
fn privacy_shortcut_targets_every_app_including_system_apps_without_a_subject() {
    for id in AppId::ALL {
        let (shell, mut ui) = setup();
        let before = (
            shell.policy().foreground(),
            shell.policy().audit().len(),
            shell.app(),
            shell.selected(),
            shell.applications().revision(),
        );
        actions(&mut ui, &shell, id, false, 500);
        let menu = ui.app_menu_layout().unwrap();
        let row = (0..menu.count)
            .find(|i| ui.app_menu_action(*i) == Some(AppMenuAction::Privacy))
            .expect("every registered app has a privacy page");
        assert!(row <= 1, "privacy immediately follows Open when available");
        assert!(ui.app_menu_enabled(AppMenuAction::Privacy));
        assert_eq!(tap(&mut ui, &shell, menu.row(row).unwrap(), 1300), None);
        assert_eq!(ui.screen(), Screen::Privacy);
        assert_eq!(ui.privacy_page(), PrivacyPage::Application(id));
        assert_eq!(ui.modal(), None);
        assert_eq!(
            before,
            (
                shell.policy().foreground(),
                shell.policy().audit().len(),
                shell.app(),
                shell.selected(),
                shell.applications().revision(),
            ),
            "consulting privacy never launches the selected app or changes its permissions"
        );
        ui.close(1700);
        ui.close(2100);
        settle(&mut ui, &shell, 2500);
        assert_eq!(ui.screen(), Screen::Applications);
        assert!(ui.app_menu_layout().is_none());
    }
}

#[test]
fn drag_to_action_works_but_cancellation_and_outside_taps_never_fall_through() {
    let (shell, mut ui) = setup();
    ui.open_search(100);
    for c in "notes".chars() {
        ui.activate(Action::Character(c), 400);
    }
    settle(&mut ui, &shell, 450);
    let (x, y) = point(ui.search_layout(500).result(0, ui.local_search_count()));
    ui.pointer(x, y, Phase::Down, &shell, 500);
    settle(&mut ui, &shell, 960);
    let (x, y) = point(ui.app_menu_layout().unwrap().row(0).unwrap());
    ui.pointer(x, y, Phase::Move, &shell, 1200);
    assert!(matches!(
        ui.pointer(x, y, Phase::Up, &shell, 1220),
        Some(Effect::Task(TaskIntent::Open {
            app: AppId::Notes,
            ..
        }))
    ));
    settle(&mut ui, &shell, 1700);
    ui.navigate(Screen::Applications, 1800);
    actions(&mut ui, &shell, AppId::Notes, false, 2200);
    let audit = shell.policy().audit().len();
    assert_eq!(tap(&mut ui, &shell, layout::header_slot(0), 3000), None);
    settle(&mut ui, &shell, 3300);
    assert_eq!(ui.modal(), None);
    assert_eq!(shell.policy().audit().len(), audit);
    actions(&mut ui, &shell, AppId::Notes, false, 3400);
    let favorite = ui.desktop().favorite(AppId::Notes);
    let (x, y) = point(ui.app_menu_layout().unwrap().row(2).unwrap());
    ui.pointer(x, y, Phase::Down, &shell, 4200);
    ui.pointer(i32::MIN, i32::MAX, Phase::Move, &shell, 4210);
    ui.pointer(x, y, Phase::Cancel, &shell, 4220);
    assert_eq!(ui.pointer(x, y, Phase::Up, &shell, 4230), None);
    assert_eq!(ui.desktop().favorite(AppId::Notes), favorite);
    assert!(matches!(ui.modal(), Some(Modal::AppMenu(_))));
}

#[test]
fn catalogue_menu_uses_the_touched_icon_and_preserves_the_library() {
    let (shell, mut ui) = setup();
    ui.navigate(Screen::Applications, 0);
    settle(&mut ui, &shell, 900);
    let dock = actions(&mut ui, &shell, AppId::Camera, false, 1000);
    let menu = ui.app_menu_layout().unwrap();
    assert_eq!(menu.icon, dock);
    assert!(
        menu.below,
        "catalogue context menu follows its visible icon"
    );
    assert_eq!(ui.screen(), Screen::Applications);
    ui.key(KeyCode::Escape, 1800);
    settle(&mut ui, &shell, 2100);
    assert_eq!(ui.modal(), None);
    assert!(ui.radial_expanded());
    let next = actions(&mut ui, &shell, AppId::Camera, false, 2200);
    assert!((next.x - dock.x).abs() <= 6 && (next.y - dock.y).abs() <= 4);
    assert_eq!(ui.app_menu_layout().unwrap().icon, next);
    let row = ui.app_menu_layout().unwrap().row(0).unwrap();
    assert!(matches!(
        tap(&mut ui, &shell, row, 3000),
        Some(Effect::Task(TaskIntent::Open {
            app: AppId::Camera,
            ..
        }))
    ));
    // 80 ms into the existing 320 ms cubic entry: eased progress is 592/1024.
    // The first frame itself now presents only the public app icon.
    let commands = frame(&mut Default::default(), &mut ui, &shell, 3100);
    let origin = commands
        .iter()
        .find_map(|c| match c {
            Command::Draw(d) if d.image == ImageId::SCENE => Some(d.bounds),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        origin,
        gen_ui::launcher_space::morph(next, layout::tasks::WINDOW, 592),
        "window opens from the menu source, not the other Camera icon"
    );
}

#[test]
fn folder_items_and_root_favorites_keep_the_touched_anchor_through_launch_and_return() {
    for menu in [false, true] {
        for (id, favorite) in [(AppId::Notes, false), (AppId::Camera, false)] {
            let (shell, mut ui) = setup();
            let mut desktop = gen_desktop::Desktop::new();
            let work = desktop.group_favorite(AppId::Notes, "Work").unwrap();
            desktop
                .place_shortcut(gen_desktop::orbit::Item::App(AppId::Camera), Some(work))
                .unwrap();
            let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
            let n = desktop.encode_preferences(&mut bytes, false, false);
            ui.restore_preferences(&bytes[..n]).unwrap();
            ui.activate(Action::Folder(work), 100);
            settle(&mut ui, &shell, 500);
            let icon = source(&ui, id, favorite, 500);
            let (x, y) = point(icon);
            assert_eq!(
                layout::hit_at(&ui, &shell, x, y, 500),
                Some(Action::Launch(id))
            );
            let (effect, opened_at) = if menu {
                ui.open(Modal::AppMenu(id), 1000);
                settle(&mut ui, &shell, 1300);
                let menu = ui.app_menu_layout().unwrap();
                assert_eq!(menu.icon, icon, "the menu belongs to the touched identity");
                (tap(&mut ui, &shell, menu.row(0).unwrap(), 2000), 2020)
            } else {
                (tap(&mut ui, &shell, icon, 1000), 1020)
            };
            assert!(
                matches!(effect, Some(Effect::Task(TaskIntent::Open { app, .. })) if app == id)
            );
            let commands = frame(&mut Default::default(), &mut ui, &shell, opened_at);
            assert!(
                !commands.iter().any(|command| matches!(command,
                    Command::Draw(d) if d.image == ImageId::SCENE
                )),
                "entry begins as the public icon, without sampling an invisible private surface"
            );
            let commands = frame(&mut Default::default(), &mut ui, &shell, opened_at + 80);
            let origin = commands
                .iter()
                .find_map(|command| match command {
                    Command::Draw(draw) if draw.image == ImageId::SCENE => Some(draw.bounds),
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                origin,
                gen_ui::launcher_space::morph(icon, layout::tasks::WINDOW, 592),
                "the first visible content follows the touched folder/favorite icon"
            );
            settle(&mut ui, &shell, opened_at + 500);
            ui.close(opened_at + 600);
            settle(&mut ui, &shell, opened_at + 1100);
            assert_eq!(ui.modal(), None);
            assert_eq!(ui.screen(), Screen::Applications);
            assert_eq!(ui.radial_level(), Some(work));
            assert_eq!(ui.app_scroll_offset(), 0);
        }
    }
}

#[test]
fn search_menu_preserves_text_and_keyboard_visibility_without_typing_behind_it() {
    use gen_ui::keyboard::{Key, layout as keys};
    for hide in [false, true] {
        let (shell, mut ui) = setup();
        ui.open_search(500);
        for c in "notes".chars() {
            ui.activate(Action::Character(c), 800);
        }
        settle(&mut ui, &shell, 1100);
        if hide {
            let (_, rect) = (0..keys::KEY_COUNT)
                .filter_map(|i| keys::key(i, ui.keyboard().layer()))
                .find(|(key, _)| *key == Key::Hide)
                .unwrap();
            tap(&mut ui, &shell, rect, 1200);
            settle(&mut ui, &shell, 1500);
        }
        ui.open(Modal::AppMenu(AppId::Notes), 1600);
        ui.key(KeyCode::Character('x'), 1900);
        assert_eq!(ui.query().as_str(), "notes");
        assert!(!ui.keyboard().visible());
        ui.close(2000);
        settle(&mut ui, &shell, 2300);
        assert!(ui.search_active());
        assert_eq!(ui.query().as_str(), "notes");
        assert_eq!(ui.keyboard().visible(), !hide);
    }
}

#[test]
fn scrolled_library_menu_anchors_to_visible_position_and_preserves_scroll() {
    let (mut shell, mut ui) = setup();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    for i in 20..45 {
        shell
            .trusted_applications_mut()
            .activate_verified(
                AppId([i; 32]),
                [4; 32],
                AppManifest {
                    target: None,
                    bundle: Text::new(&format!("org.test.scroll{i}")).unwrap(),
                    name: Text::literal("Application"),
                    description: Text::EMPTY,
                    version: 1,
                    abi: 4,
                    data_schema: 1,
                    icon_color: 0x88ccbb,
                    permissions: Permissions::NONE,
                    fields: [None; FIELD_CAPACITY],
                    integration: None,
                },
                [8; 32],
                0,
            )
            .unwrap();
    }
    ui.sync_applications(&shell);
    ui.activate(Action::ToggleLibraryExpanded, 90);
    ui.activate(Action::ReducedMotion, 100);
    let icon = source(&ui, AppId::Notes, false, 500);
    enter_edit(&mut ui, &shell, icon, 500);
    let viewport = ui.launcher_layout(1000).apps_viewport();
    let x = viewport.x + viewport.w - 2;
    let y = viewport.y + viewport.h - 4;
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    ui.pointer(x, y - 262, Phase::Move, &shell, 1100);
    ui.pointer(x, y - 262, Phase::Up, &shell, 1200);
    settle(&mut ui, &shell, 1500);
    let scroll = ui.app_scroll_offset();
    assert!(scroll > 100);
    // The first row is clipped: even a small remaining slice retains its anchor.
    let icon = (0..ui.library_item_count())
        .filter_map(|i| ui.library_placement(i, 1600))
        .map(|p| p.icon)
        .find(|r| r.y < viewport.y && r.y + r.h > viewport.y)
        .expect("a clipped row remains touchable at the viewport edge");
    let x = icon.x + icon.w / 2;
    let y = viewport.y + 3;
    ui.pointer(x, y, Phase::Down, &shell, 1600);
    ui.pointer(x, y, Phase::Up, &shell, 1620);
    assert_eq!(ui.app_menu_layout().unwrap().icon, icon);
    ui.close(1800);
    settle(&mut ui, &shell, 2100);
    assert_eq!(ui.app_scroll_offset(), scroll);
    assert_eq!(ui.screen(), Screen::Applications);
}

#[test]
fn placement_and_touch_rows_remain_inside_every_screen_edge() {
    for x in [0, 32, 200, 400, gen_ui::WIDTH as i32 - 1] {
        for y in [0, 80, 160, 370, gen_ui::HEIGHT as i32 - 1] {
            for count in 1..=6 {
                let menu = layout::app_menu::MenuLayout::new(Rect::new(x, y, 64, 64), count);
                assert!(
                    menu.panel.x >= 16 && menu.panel.x + menu.panel.w <= gen_ui::WIDTH as i32 - 16
                );
                assert!(
                    menu.panel.y >= 80 && menu.panel.y + menu.panel.h <= gen_ui::HEIGHT as i32 - 28
                );
                assert_eq!(
                    menu.panel.h,
                    layout::app_menu::HEADER + layout::app_menu::ROW * count as i32 + 8
                );
                assert!(
                    menu.panel.h <= 400,
                    "six bounded actions, including the live-task close"
                );
                assert!(menu.icon.y + menu.icon.h <= gen_ui::HEIGHT as i32 - 20);
                for i in 0..count {
                    let (x, y) = point(menu.row(i).unwrap());
                    assert_eq!(menu.row_at(x, y), Some(i));
                }
                assert!(menu.row(count).is_none());
            }
        }
    }
}

#[test]
fn uninstall_requires_confirmation_and_stale_menus_are_revoked() {
    let (mut shell, mut ui) = setup();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let id = AppId([41; 32]);
    shell
        .trusted_applications_mut()
        .activate_verified(
            id,
            [4; 32],
            AppManifest {
                target: None,
                bundle: Text::literal("org.test.menu"),
                name: Text::literal("Menu Test"),
                description: Text::EMPTY,
                version: 1,
                abi: 4,
                data_schema: 1,
                icon_color: 0x88ccbb,
                permissions: Permissions::NONE,
                fields: [None; FIELD_CAPACITY],
                integration: None,
            },
            [8; 32],
            0,
        )
        .unwrap();
    ui.sync_applications(&shell);
    actions(&mut ui, &shell, id, false, 500);
    assert!(!(0..4).any(|i| ui.app_menu_action(i) == Some(AppMenuAction::Uninstall)));
    ui.close(1300);
    settle(&mut ui, &shell, 1600);
    ui.set_secure_storage(true);
    actions(&mut ui, &shell, id, false, 1700);
    assert_eq!(ui.app_menu_layout().unwrap().count, 3);
    let row = ui.app_menu_layout().unwrap().row(2).unwrap();
    assert_eq!(tap(&mut ui, &shell, row, 2500), None);
    assert_eq!(ui.modal(), Some(Modal::ConfirmUninstall(id)));
    assert!(shell.applications().get(id).is_some());
    ui.close(2800);
    settle(&mut ui, &shell, 3100);
    assert!(ui.app_menu_layout().is_none());
    actions(&mut ui, &shell, id, false, 3200);
    shell
        .trusted_applications_mut()
        .uninstall(id, 4000)
        .unwrap();
    ui.sync_applications(&shell);
    assert!(ui.app_menu_layout().is_none());
    actions(&mut ui, &shell, AppId::Notes, false, 4200);
    ui.revoke_private_content(5000);
    assert!(ui.app_menu_layout().is_none());
}

#[test]
fn keyboard_requires_explicit_selection_and_reduced_motion_is_immediate() {
    let (shell, mut ui) = setup();
    ui.activate(Action::ReducedMotion, 500);
    actions(&mut ui, &shell, AppId::Notes, false, 700);
    assert_eq!(ui.progress(1420), 1024);
    assert_eq!(ui.key(KeyCode::Enter, 1500), None);
    assert!(matches!(ui.modal(), Some(Modal::AppMenu(_))));
    ui.key(KeyCode::Down, 1600);
    assert!(matches!(
        ui.key(KeyCode::Enter, 1610),
        Some(Effect::Task(TaskIntent::Open {
            app: AppId::Notes,
            ..
        }))
    ));
}

#[test]
fn gpu_reuses_the_launcher_without_fullscreen_blur_on_each_menu_frame() {
    let (shell, mut ui) = setup();
    let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
    frame(&mut renderer, &mut ui, &shell, 400);
    ui.open(Modal::AppMenu(AppId::Notes), 1000);
    for now in [1000, 1040, 1100, 1180, 2000] {
        let commands = frame(&mut renderer, &mut ui, &shell, now);
        assert_eq!(
            commands
                .iter()
                .filter(|c| matches!(
                    c,
                    Command::Blur {
                        source: ImageId::SCENE,
                        target: ImageId::MODAL,
                        ..
                    }
                ))
                .count(),
            usize::from(now == 1000)
        );
        assert_eq!(
            commands
                .iter()
                .filter(|c| matches!(
                    c,
                    Command::Begin {
                        target: ImageId::SCENE,
                        ..
                    }
                ))
                .count(),
            usize::from(now == 1000)
        );
        if now >= 1180 {
            let panel = ui.app_menu_layout().unwrap().panel;
            assert!(
                commands
                    .iter()
                    .any(|command| matches!(command, Command::Draw(draw)
                if draw.primitive == gen_graphics::Primitive::Glass
                    && draw.image == ImageId::SCENE
                    && gen_graphics::glass::filtered_source(draw) == ImageId::MODAL
                    && draw.bounds == panel && draw.source == panel
                    && draw.parameters[4] <= 80
                    && draw.parameters[5] & 255 == 255)),
                "menu transmits only its filtered composed scene, retaining sharp rim refraction"
            );
        }
    }
    ui.close(2100);
    let commands = frame(&mut renderer, &mut ui, &shell, 2400);
    for image in [ImageId::SCENE, ImageId::MODAL] {
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, Command::Begin { target, clear: 0 } if *target == image))
        );
    }
}
