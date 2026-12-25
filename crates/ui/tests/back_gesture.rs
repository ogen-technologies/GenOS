use gen_app_contract::{
    AppId, Resource,
    scene::{AppEvent, AppScene},
};
use gen_shell::Shell;
use gen_ui::{Action, Modal, Phase, PrivacyPage, Screen, UiState};
fn detail() -> (Shell, Box<UiState>) {
    let shell = Shell::new();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.navigate(Screen::Privacy, 0);
    ui.activate(
        Action::InspectPermission(AppId::Atlas, Resource::Microphone),
        500,
    );
    (shell, ui)
}
fn swipe(ui: &mut UiState, shell: &Shell, start: (i32, i32), end: (i32, i32), duration: u64) {
    assert!(
        ui.pointer(start.0, start.1, Phase::Down, shell, 1000)
            .is_none()
    );
    assert!(
        ui.pointer(end.0, end.1, Phase::Up, shell, 1000 + duration)
            .is_none()
    );
}
#[test]
fn short_edge_flick_and_long_inset_swipe_return_exactly_one_parent() {
    for (start, end, time) in [((8, 360), (54, 364), 100), ((80, 360), (235, 370), 600)] {
        let (shell, mut ui) = detail();
        let audit = shell.policy().audit().len();
        swipe(&mut ui, &shell, start, end, time);
        assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Atlas));
        assert!(ui.navigation_style(1000 + time).is_some());
        assert_eq!(shell.policy().audit().len(), audit);
    }
}
#[test]
fn taps_vertical_leftwards_small_inset_and_cancel_cannot_go_back() {
    for (start, end, time) in [
        ((8, 360), (12, 362), 90),
        ((8, 360), (40, 520), 100),
        ((80, 360), (120, 360), 60),
        ((120, 360), (400, 360), 300),
        ((8, 360), (54, 360), 500),
    ] {
        let (shell, mut ui) = detail();
        swipe(&mut ui, &shell, start, end, time);
        assert_eq!(
            ui.privacy_page(),
            PrivacyPage::Permission(AppId::Atlas, Resource::Microphone)
        );
    }
    let (shell, mut ui) = detail();
    ui.pointer(5, 360, Phase::Down, &shell, 1000);
    ui.pointer(150, 360, Phase::Move, &shell, 1100);
    ui.pointer(170, 360, Phase::Cancel, &shell, 1120);
    assert_eq!(
        ui.privacy_page(),
        PrivacyPage::Permission(AppId::Atlas, Resource::Microphone)
    );
}
#[test]
fn application_back_is_a_native_event_and_never_an_exit_or_click() {
    let shell = Shell::new();
    let mut ui = Box::new(UiState::new());
    ui.activate(Action::ReducedMotion, 0);
    ui.open(Modal::Application(AppId::Contacts), 0);
    let mut scene = AppScene::default();
    scene.chrome.can_go_back = true;
    ui.show_application(AppId::Contacts, scene, 0);
    swipe(&mut ui, &shell, (4, 260), (62, 260), 100);
    assert_eq!(
        ui.take_application_event(),
        Some((AppId::Contacts, AppEvent::Back))
    );
    assert_eq!(ui.modal(), Some(Modal::Application(AppId::Contacts)));
    scene.chrome.can_go_back = false;
    ui.show_application(AppId::Contacts, scene, 1200);
    ui.pointer(4, 260, Phase::Down, &shell, 2000);
    ui.pointer(200, 260, Phase::Up, &shell, 2100);
    assert_eq!(ui.take_application_event(), None);
    assert_eq!(ui.modal(), Some(Modal::Application(AppId::Contacts)));
}

#[test]
fn back_gesture_stays_out_of_header_bottom_and_covered_surfaces() {
    for y in [24, gen_ui::HEIGHT as i32 - 8] {
        let (shell, mut ui) = detail();
        swipe(&mut ui, &shell, (4, y), (180, y), 100);
        assert_eq!(
            ui.privacy_page(),
            PrivacyPage::Permission(AppId::Atlas, Resource::Microphone)
        );
    }
    let (shell, mut ui) = detail();
    ui.open(Modal::Controls, 800);
    swipe(&mut ui, &shell, (4, 360), (180, 360), 100);
    assert_eq!(ui.modal(), Some(Modal::Controls));
    assert_eq!(
        ui.privacy_page(),
        PrivacyPage::Permission(AppId::Atlas, Resource::Microphone)
    );
}

#[test]
fn launcher_close_never_dispatches_back_to_a_background_child_view() {
    let mut ui = Box::new(UiState::new());
    ui.activate(Action::ReducedMotion, 0);
    ui.open(Modal::Application(AppId::Contacts), 0);
    let mut scene = AppScene::default();
    scene.chrome.can_go_back = true;
    ui.show_application(AppId::Contacts, scene, 0);
    ui.activate(Action::CenterHome, 1000);
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(ui.modal(), None);
    ui.close(1500);
    assert_eq!(ui.take_application_event(), None);
}

#[test]
fn repaint_during_edge_tracking_does_not_steal_the_gesture_and_cancel_settles_back() {
    let (shell, mut ui) = detail();
    ui.pointer(8, 360, Phase::Down, &shell, 1000);
    ui.pointer(104, 360, Phase::Move, &shell, 1100);
    let tracked = ui.navigation_style(1100).unwrap();
    assert_eq!(tracked.from.x, 95); // 96 logical px quantized through Q10.
    ui.system_changed(); // battery/status/catalogue repaint, same route.
    assert_eq!(ui.navigation_style(1150), Some(tracked));
    ui.pointer(120, 360, Phase::Cancel, &shell, 1160);
    let cancelled = ui.navigation_style(1160).unwrap();
    assert!(cancelled.from.x > 0);
    assert!(ui.navigation_style(1190).unwrap().from.x < cancelled.from.x);
    assert!(ui.navigation_style(1500).is_none());
    assert_eq!(
        ui.privacy_page(),
        PrivacyPage::Permission(AppId::Atlas, Resource::Microphone)
    );
    ui.pointer(8, 360, Phase::Down, &shell, 2000);
    ui.pointer(108, 360, Phase::Move, &shell, 2100);
    ui.system_changed();
    ui.pointer(208, 360, Phase::Up, &shell, 2200);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Atlas));
    assert!(ui.navigation_style(2200).unwrap().from.x > 190);
}

#[test]
fn native_routes_follow_the_finger_keep_real_parents_and_clear_on_revocation() {
    use gen_app_contract::scene::{Navigation, NavigationChange as N};
    let mut shell = Shell::new();
    shell
        .trusted_applications_mut()
        .trusted_policy_mut()
        .set_locked(false, 0)
        .unwrap();
    shell
        .trusted_applications_mut()
        .launch(AppId::Contacts, 0)
        .unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.open(Modal::Application(AppId::Contacts), 0);
    let mut root = AppScene {
        navigation: Navigation {
            route: 1,
            parent: 0,
            change: N::Reset,
        },
        ..Default::default()
    };
    ui.show_application(AppId::Contacts, root, 500);
    let mut child = AppScene::default();
    child.chrome.can_go_back = true;
    child.navigation = Navigation {
        route: 2,
        parent: 1,
        change: N::Push,
    };
    ui.show_application(AppId::Contacts, child, 1000);
    assert_eq!(
        ui.native_navigation_style(1000).unwrap().to.x,
        gen_ui::WIDTH as i32
    );
    ui.pointer(8, 360, Phase::Down, &shell, 1500);
    ui.pointer(128, 360, Phase::Move, &shell, 1600);
    let tracked = ui.native_navigation_style(1600).unwrap();
    assert_eq!(tracked.from.x, 120);
    child.navigation.change = N::Keep;
    ui.show_application(AppId::Contacts, child, 1610);
    ui.system_changed();
    assert_eq!(ui.native_navigation_style(1650), Some(tracked));
    ui.pointer(140, 360, Phase::Up, &shell, 1660);
    assert_eq!(
        ui.take_application_event(),
        Some((AppId::Contacts, AppEvent::Back))
    );
    assert_eq!(ui.take_application_event(), None);
    // Slow service response: keep the actual parent, without a blank frame.
    assert_eq!(ui.native_navigation_style(2200).unwrap().from.clip.w, 0);
    root.navigation.change = N::Pop;
    ui.show_application(AppId::Contacts, root, 2200);
    assert_eq!(ui.native_navigation_style(2200).unwrap().to.x, 0);
    child.navigation.change = N::Push;
    ui.show_application(AppId::Contacts, child, 2500);
    shell
        .trusted_applications_mut()
        .close(AppId::Contacts, 2600)
        .unwrap();
    shell
        .trusted_applications_mut()
        .launch(AppId::Contacts, 2601)
        .unwrap();
    // Coalesced snapshots must not rebind cached pixels to a new instance.
    ui.sync_applications(&shell);
    assert!(ui.native_navigation_style(2601).is_none());
    ui.clear_private_view(2700);
    assert!(ui.native_navigation_style(2700).is_none());
}

#[test]
fn left_hand_uses_the_right_edge_and_cancel_retains_the_last_visible_pose() {
    use gen_desktop::Handedness;
    for (start, end, duration) in [(8, 54, 100), (80, 235, 600)] {
        let (shell, mut ui) = detail();
        ui.activate(Action::Handedness(Handedness::Left), 800);
        swipe(
            &mut ui,
            &shell,
            (480 - start, 360),
            (480 - end, 360),
            duration,
        );
        assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Atlas));
        assert!(ui.navigation_style(1000 + duration).unwrap().from.x < 0);
    }
    let (shell, mut ui) = detail();
    ui.activate(Action::Handedness(Handedness::Left), 800);
    swipe(&mut ui, &shell, (8, 360), (180, 360), 100);
    assert_eq!(
        ui.privacy_page(),
        PrivacyPage::Permission(AppId::Atlas, Resource::Microphone)
    );
    ui.pointer(472, 360, Phase::Down, &shell, 1500);
    ui.pointer(376, 360, Phase::Move, &shell, 1600);
    let tracked = ui.navigation_style(1600).unwrap();
    assert_eq!(tracked.from.x, -95);
    ui.pointer(i32::MIN, i32::MAX, Phase::Cancel, &shell, 1620);
    assert_eq!(ui.navigation_style(1620), Some(tracked));
    assert!(ui.navigation_style(1650).unwrap().from.x > tracked.from.x);
    assert!(ui.navigation_style(2000).is_none());
    assert_eq!(
        ui.privacy_page(),
        PrivacyPage::Permission(AppId::Atlas, Resource::Microphone)
    );
    ui.pointer(472, 360, Phase::Down, &shell, 2100);
    ui.pointer(272, 360, Phase::Up, &shell, 2300);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Atlas));
    assert!(ui.navigation_style(2300).unwrap().from.x < -190);
}

#[test]
fn mirrored_native_back_keeps_real_parent_and_waits_for_exactly_one_native_reply() {
    use gen_app_contract::scene::{Navigation, NavigationChange as N};
    use gen_desktop::Handedness;
    let mut shell = Shell::new();
    shell
        .trusted_applications_mut()
        .trusted_policy_mut()
        .set_locked(false, 0)
        .unwrap();
    shell
        .trusted_applications_mut()
        .launch(AppId::Contacts, 0)
        .unwrap();
    let mut ui = UiState::new();
    ui.activate(Action::Handedness(Handedness::Left), 0);
    ui.sync_applications(&shell);
    ui.open(Modal::Application(AppId::Contacts), 0);
    let mut root = AppScene {
        navigation: Navigation {
            route: 1,
            parent: 0,
            change: N::Reset,
        },
        ..Default::default()
    };
    ui.show_application(AppId::Contacts, root, 500);
    let mut child = AppScene::default();
    child.chrome.can_go_back = true;
    child.navigation = Navigation {
        route: 2,
        parent: 1,
        change: N::Push,
    };
    ui.show_application(AppId::Contacts, child, 1000);
    assert_eq!(
        ui.native_navigation_style(1000).unwrap().to.x,
        -(gen_ui::WIDTH as i32)
    );
    ui.pointer(472, 360, Phase::Down, &shell, 1500);
    ui.pointer(352, 360, Phase::Move, &shell, 1600);
    let tracked = ui.native_navigation_style(1600).unwrap();
    assert_eq!(tracked.from.x, -120);
    ui.pointer(352, 360, Phase::Cancel, &shell, 1620);
    assert_eq!(ui.native_navigation_style(1620), Some(tracked));
    assert_eq!(ui.take_application_event(), None);
    ui.pointer(472, 360, Phase::Down, &shell, 2000);
    ui.pointer(340, 360, Phase::Up, &shell, 2100);
    assert_eq!(
        ui.take_application_event(),
        Some((AppId::Contacts, AppEvent::Back))
    );
    assert_eq!(ui.take_application_event(), None);
    assert_eq!(ui.modal(), Some(Modal::Application(AppId::Contacts)));
    assert_eq!(ui.native_navigation_style(2400).unwrap().from.clip.w, 0);
    root.navigation.change = N::Pop;
    ui.show_application(AppId::Contacts, root, 2400);
    assert_eq!(ui.native_navigation_style(2400).unwrap().to.x, 0);
}
