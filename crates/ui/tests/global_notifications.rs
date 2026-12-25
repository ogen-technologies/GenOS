#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{AppId, Text, notifications::*};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, DeviceScreen, Modal, Renderer, UiState, gpu_scene::SceneRenderer, layout};
fn notices(title: &str) -> Projection {
    let mut p = Projection {
        revision: 4,
        ..Projection::default()
    };
    for (index, target) in [
        Target::System { code: 1 },
        Target::Application {
            application: AppId::Notes,
            channel: 7,
        },
    ]
    .into_iter()
    .enumerate()
    {
        p.entries[index] = Some(Entry {
            token: Token {
                id: index as u64 + 1,
                revision: index as u64 + 1,
                security_epoch: 4,
            },
            source: if index == 0 {
                AppId::Settings
            } else {
                AppId::Notes
            },
            target,
            count: 1,
            at: 100,
            pinned: false,
            private: true,
            title: Text::new(title).unwrap(),
            body: Text::literal("A private notification preview"),
        });
    }
    p
}
#[test]
fn home_summary_uses_real_geometry_and_lock_retires_contents_on_cpu_and_gpu_without_allocations() {
    let shell = Shell::new();
    let mut ui = Box::new(UiState::new());
    ui.activate(Action::ReducedMotion, 0);
    assert!(ui.apply_notifications(notices("Alice"), ui.connectivity_epoch()));
    let l = ui.launcher_layout(1000);
    for slot in 0..2 {
        let r = ui.notification_summary_rect(1000, slot);
        assert!(r.y > l.clock.y + l.clock.h && r.y + r.h < l.search.y);
        assert_eq!(
            layout::hit_at(&ui, &shell, r.x + 10, r.y + 10, 1000),
            Some(Action::NotificationControl(
                gen_ui::NotificationControl::Inbox(Some(if slot == 0 {
                    Origin::System
                } else {
                    Origin::Application
                }))
            ))
        );
    }
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut gpu = Box::<SceneRenderer>::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let (_, counts) = allocations::measure(|| {
        renderer.render(&mut pixels, &mut ui, &shell, 1000);
        gpu.render(
            &mut SceneFrame::new(&mut arena, 1),
            &mut ui,
            &shell,
            1000,
            4,
        );
    });
    assert_eq!(counts, allocations::Counts::default());
    let previous_epoch = ui.connectivity_epoch();
    ui.lock_prompt(1200);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    assert_eq!(ui.notification_count(), 2);
    for i in 0..2 {
        let e = ui.notification(i).unwrap();
        assert!(e.body.is_empty() && !e.private);
        assert!(!e.title.as_str().contains("Alice"));
    }
    assert!(!ui.apply_notifications(notices("late private content"), previous_epoch));
    let (_, counts) = allocations::measure(|| {
        renderer.render(&mut pixels, &mut ui, &shell, 1500);
        gpu.render(
            &mut SceneFrame::new(&mut arena, 2),
            &mut ui,
            &shell,
            1500,
            4,
        );
    });
    assert_eq!(counts, allocations::Counts::default());
    let locked = pixels.clone();
    let mut alternate = Box::new(UiState::new());
    alternate.activate(Action::ReducedMotion, 0);
    alternate.apply_notifications(
        notices("Bob: another secret"),
        alternate.connectivity_epoch(),
    );
    alternate.lock_prompt(1200);
    let mut other_pixels = vec![0; gen_ui::PIXELS];
    let mut other_cache = vec![0; gen_ui::CACHE_PIXELS];
    Renderer::new(&mut other_cache).unwrap().render(
        &mut other_pixels,
        &mut alternate,
        &shell,
        1500,
    );
    assert_eq!(
        locked, other_pixels,
        "lock-screen pixels must not depend on private notification titles"
    );
    ui.session_opened(1600);
    let summary = ui.notification(0).unwrap();
    let target = summary.target;
    let token = summary.token;
    assert_eq!(ui.activate(Action::Notification(token), 1601), None);
    assert_eq!(ui.open_notification_target(target, 1602), None);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.screen(), gen_ui::Screen::Home);
    assert!(ui.apply_notifications(notices("Current content"), ui.connectivity_epoch()));
    assert_eq!(
        ui.notification(0).unwrap().title.as_str(),
        "Current content"
    );
    ui.revoke_private_content(1700);
    assert_eq!(
        ui.notification_count(),
        0,
        "a fault or privacy revocation clears even public summaries"
    );
}

#[test]
fn automatic_refresh_requires_an_authenticated_store_but_explicit_panel_refresh_remains_available()
{
    let mut ui = UiState::new();
    assert_eq!(
        ui.take_notification_refresh(),
        None,
        "a diskless launcher has no authenticated notification store to load"
    );
    ui.set_secure_storage(true);
    assert!(matches!(
        ui.take_notification_refresh(),
        Some(gen_ui::Effect::RefreshNotifications { .. })
    ));
    assert_eq!(ui.take_notification_refresh(), None);
    ui.open(Modal::Notifications, 1);
    assert!(matches!(
        ui.take_notification_refresh(),
        Some(gen_ui::Effect::RefreshNotifications { .. })
    ));
}

#[test]
fn side_button_and_delayed_service_locks_keep_only_public_summaries_until_revocation() {
    use gen_hal::SystemButton;
    use gen_system::setup::{BootPhase, Projection as SystemProjection};

    let mut ui = UiState::new();
    ui.set_secure_storage(true);
    let mut projection = notices("Secret sender and subject");
    projection.entries[1].as_mut().unwrap().target = Target::Conversation {
        subscription: 29,
        conversation: 41,
    };
    let old_epoch = ui.connectivity_epoch();
    assert!(ui.apply_notifications(projection, old_epoch));
    assert_eq!(
        ui.system_button(SystemButton::Power, 100),
        Some(gen_ui::Effect::Lock(true))
    );
    // The client restriction, background acknowledgement and system projection
    // can all repeat this boundary. None may turn it into a general revocation.
    let (_, cost) = allocations::measure(|| {
        ui.lock_prompt(110);
        ui.system_projection(
            SystemProjection {
                phase: BootPhase::Locked,
                ..SystemProjection::LOADING
            },
            120,
        );
        ui.lock_prompt(130);
    });
    assert_eq!(cost, allocations::Counts::default());
    assert_eq!(ui.device_screen(), DeviceScreen::Off);
    assert_eq!(ui.notification_count(), 2);
    for index in 0..ui.notification_count() {
        let entry = ui.notification(index).unwrap();
        assert!(!entry.private && entry.body.is_empty());
        assert!(matches!(entry.target, Target::Summary { .. }));
        assert!(!entry.target.valid());
        assert!(!entry.title.as_str().contains("Secret"));
    }
    assert!(!ui.apply_notifications(notices("Late secret"), old_epoch));
    assert_eq!(ui.system_button(SystemButton::Power, 140), None);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    assert_eq!(ui.notification_count(), 2);
    assert_eq!(ui.take_notification_refresh(), None);
    ui.revoke_private_content(150);
    ui.lock_prompt(160);
    assert_eq!(
        ui.notification_count(),
        0,
        "a fault, permission revocation or account-scope retirement remains stronger than a lock"
    );
}

#[test]
fn preferences_keep_user_policy_and_reject_late_replies_while_banners_expire_without_idle_animation()
 {
    use gen_app_contract::notifications::management as prefs;
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    let mut projection = notices("A private alert");
    let token = projection.entries[1].as_ref().unwrap().token;
    projection.alert = Some(Alert {
        token,
        banner: true,
        sound: false,
        vibration: false,
    });
    assert!(ui.apply_notifications_at(projection, ui.connectivity_epoch(), 100));
    assert!(ui.notification_banner(101).is_some());
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut gpu = Box::<SceneRenderer>::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let shell = Shell::new();
    let (_, cost) = allocations::measure(|| {
        renderer.render(&mut pixels, &mut ui, &shell, 200);
        gpu.render(&mut SceneFrame::new(&mut arena, 1), &mut ui, &shell, 200, 4);
    });
    assert_eq!(
        cost,
        allocations::Counts::default(),
        "visible banner uses the shared allocation-free CPU/GPU path"
    );
    assert!(!ui.notification_banner_animating(101));
    assert_eq!(ui.presentation_deadline(), Some(4100));
    assert_eq!(
        layout::hit_at(&ui, &Shell::new(), 48, 110, 101),
        Some(Action::Notification(token))
    );
    ui.activate(
        Action::NotificationControl(gen_ui::NotificationControl::Preferences),
        200,
    );
    let request = match ui.take_notification_management().unwrap() {
        gen_ui::Effect::NotificationManage(request) => request,
        _ => panic!("typed preference request"),
    };
    let mut preferences = prefs::Projection {
        revision: 4,
        ..prefs::Projection::default()
    };
    preferences.channels[0] = Some(prefs::Channel {
        key: prefs::ChannelKey {
            application: AppId::Notes,
            channel: 7,
            generation: 9,
        },
        label: Text::literal("Updates"),
        subscribed: true,
        sequence: 4,
        policy: prefs::Policy::DEFAULT,
    });
    assert!(ui.apply_notification_preferences(request, preferences, None));
    let r = ui.notification_policy_button(1, 1);
    let action = layout::hit_at(&ui, &Shell::new(), r.x + 12, r.y + 12, 210).unwrap();
    assert!(matches!(
        action,
        Action::NotificationControl(gen_ui::NotificationControl::Manage(
            prefs::Command::SetPolicy(_, prefs::Policy { banner: false, .. })
        ))
    ));
    ui.activate(action, 210);
    let request = match ui.take_notification_management().unwrap() {
        gen_ui::Effect::NotificationManage(request) => request,
        _ => panic!(),
    };
    assert!(
        ui.notification_preferences().unwrap().channels[0]
            .as_ref()
            .unwrap()
            .policy
            .banner,
        "no optimistic mutation before durable service acknowledgement"
    );
    ui.lock_prompt(211);
    assert!(!ui.apply_notification_preferences(request, prefs::Projection::default(), None));
    assert!(ui.notification_preferences().is_none());
    assert!(ui.notification_banner(212).is_none());
    assert_eq!(ui.presentation_deadline(), None);
    assert_eq!(ui.notification_count(), 2);
}

#[test]
fn locked_push_capsules_project_only_a_bounded_public_aggregate_without_routable_entries() {
    let mut ui = UiState::new();
    ui.lock_prompt(1);
    ui.apply_push_pending(255);
    assert_eq!(ui.push_pending_count(), 8);
    assert_eq!(ui.notification_count(), 0);
    assert!(ui.notification(0).is_none());
    let shell = Shell::new();
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let (_, counts) = allocations::measure(|| {
        renderer.render(&mut pixels, &mut ui, &shell, 200);
    });
    assert_eq!(counts, allocations::Counts::default());
    ui.revoke_private_content(300);
    assert_eq!(ui.push_pending_count(), 0);
}

#[test]
fn refused_preferences_keep_committed_policy_and_allow_only_the_current_request_to_finish() {
    use gen_app_contract::{AppError, notifications::management as prefs};
    let mut ui = UiState::new();
    ui.apply_notifications(notices("Updates"), ui.connectivity_epoch());
    ui.activate(
        Action::NotificationControl(gen_ui::NotificationControl::Inbox(None)),
        100,
    );
    ui.activate(
        Action::NotificationControl(gen_ui::NotificationControl::Preferences),
        101,
    );
    let gen_ui::Effect::NotificationManage(refresh) = ui.take_notification_management().unwrap()
    else {
        panic!("refresh");
    };
    let committed = prefs::Projection {
        revision: 12,
        push: true,
        system_policy: prefs::Policy {
            sound: true,
            ..prefs::Policy::DEFAULT
        },
        ..Default::default()
    };
    assert!(ui.apply_notification_preferences(refresh, committed, None));
    ui.manage_notification(prefs::Command::Focus(true), 102);
    let gen_ui::Effect::NotificationManage(first) = ui.take_notification_management().unwrap()
    else {
        panic!("first request");
    };
    assert!(ui.notification_pending());
    assert!(ui.apply_notification_preferences(first, Default::default(), Some(AppError::Busy)));
    assert!(!ui.notification_pending());
    assert!(ui.notification_error());
    let retained = ui.notification_preferences().unwrap();
    assert_eq!(retained.revision, 12);
    assert!(retained.push && retained.system_policy.sound);
    assert!(
        !retained.focus,
        "a refused update cannot replace the committed policy"
    );
    ui.manage_notification(prefs::Command::Focus(true), 103);
    let gen_ui::Effect::NotificationManage(retry) = ui.take_notification_management().unwrap()
    else {
        panic!("retry");
    };
    assert!(retry.generation > first.generation);
    assert!(!ui.apply_notification_preferences(first, Default::default(), Some(AppError::Busy)));
    assert!(
        ui.notification_pending(),
        "a delayed denial cannot clear a newer request"
    );
    assert!(ui.apply_notification_preferences(
        retry,
        prefs::Projection {
            revision: 13,
            focus: true,
            push: true,
            ..Default::default()
        },
        None
    ));
    assert!(!ui.notification_pending());
    assert!(ui.notification_preferences().unwrap().focus);
}
