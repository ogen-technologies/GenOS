use super::*;
extern crate std;
use alloc::{sync::Arc, vec};
use gen_app_contract::{
    Text,
    scene::{AppScene, Node, NodeKind},
};

fn scene() -> AppScene {
    let mut s = AppScene {
        title: Text::literal("Scene"),
        ..AppScene::default()
    };
    s.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Label,
        x: 24,
        y: 24,
        width: 200,
        height: 44,
        text: Text::literal("Retained window"),
        value: 0,
    });
    s
}
#[test]
fn resizing_coalesces_viewports_and_rejects_old_scenes_and_cancelled_geometry() {
    let mut ui = UiState::new();
    ui.set_window_mode(Mode::Windowed, 0);
    let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { app, request })) =
        ui.open_desktop_window(AppId::Notes, Rect::new(0, 0, 44, 44), 0)
    else {
        panic!("open");
    };
    assert!(ui.complete_application(app, request, scene(), 1));
    let first = ui.take_viewport_request().unwrap();
    assert!(ui.take_viewport_request().is_none());
    let s = AppScene {
        viewport: Some(first.viewport),
        ..scene()
    };
    assert!(ui.complete_application(app, request, s, 2));
    ui.presented(800);
    let w = ui.desktop_window(app).unwrap();
    let r = ui.desktop_window_resize_target(w);
    let (x, y) = (r.x + 12, r.y + 12);
    ui.desktop_pointer(x, y, Phase::Down, 900);
    ui.desktop_pointer(x - 24, y - 24, Phase::Move, 920);
    let stale = ui.take_viewport_request().unwrap();
    ui.desktop_pointer(x - 40, y - 40, Phase::Move, 940);
    let latest = ui.take_viewport_request().unwrap();
    assert!(latest.viewport.revision > stale.viewport.revision);
    assert!(!ui.complete_application(
        app,
        request,
        AppScene {
            viewport: Some(stale.viewport),
            ..scene()
        },
        950
    ));
    ui.desktop_pointer(x, y, Phase::Cancel, 960);
    let restored = ui.take_viewport_request().unwrap();
    assert_eq!(ui.desktop_window(app).unwrap().bounds, w.bounds);
    assert!(restored.viewport.revision > latest.viewport.revision);
    assert!(!ui.complete_application(
        app,
        request,
        AppScene {
            viewport: Some(latest.viewport),
            ..scene()
        },
        970
    ));
}

#[test]
fn virtualized_scroll_keeps_partial_rows_coalesces_and_survives_mid_gesture_ack() {
    use gen_app_contract::scene::ScrollWindow;
    let mut ui = UiState::new();
    ui.set_window_mode(Mode::Windowed, 0);
    let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { app, request })) =
        ui.open_desktop_window(AppId::Notes, Rect::new(0, 0, 44, 44), 0)
    else {
        panic!("open");
    };
    assert!(ui.complete_application(app, request, scene(), 1));
    let metrics = ui.take_viewport_request().unwrap().viewport;
    let base = AppScene {
        viewport: Some(metrics),
        scroll: Some(ScrollWindow {
            offset: 0,
            window_start: 0,
            content_height: 1600,
        }),
        ..scene()
    };
    assert!(ui.complete_application(app, request, base, 2));
    ui.presented(800);
    let area = ui.desktop_layout(app).unwrap();
    let (x, y) = (area.content.x + 180, area.content.y + 180);
    ui.desktop_pointer(x, y, Phase::Down, 900);
    ui.desktop_pointer(x, y - 90, Phase::Move, 920);
    let first = ui.take_scroll_request().unwrap();
    assert_eq!(first.offset, 90);
    let ack = AppScene {
        scroll: Some(ScrollWindow {
            offset: 90,
            window_start: 88,
            content_height: 1600,
        }),
        ..base
    };
    assert!(ui.complete_application(app, request, ack, 930));
    assert!(ui.desktop_windows.capture.is_some());
    ui.desktop_pointer(x, y - 130, Phase::Move, 940);
    let next = ui.take_scroll_request().unwrap();
    assert_eq!(next.offset, 130);
    assert_eq!(ui.desktop_scroll(app), 130);
    assert!(!ui.complete_application(app, request, ack, 950));
    let last = AppScene {
        scroll: Some(ScrollWindow {
            offset: 130,
            window_start: 88,
            content_height: 1600,
        }),
        ..base
    };
    assert!(ui.complete_application(app, request, last, 960));
    assert_eq!(ui.desktop_content_offset(app, Some(&last)), -42);
    ui.desktop_pointer(x, y - 130, Phase::Up, 970);
    assert!(ui.take_scroll_request().is_none());
}
#[test]
fn eight_retained_scenes_text_and_atlases_are_independent_of_four_executable_residents() {
    let mut ui = UiState::new();
    std::println!(
        "desktop metadata UiState={} Workspace={} AppScene={}",
        core::mem::size_of::<UiState>(),
        core::mem::size_of_val(&*ui.workspace),
        core::mem::size_of::<AppScene>()
    );
    ui.set_window_mode(Mode::Windowed, 0);
    let document = gen_vector::compiler::compile(
        r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="red"/></svg>"#,
    )
    .unwrap();
    let resource =
        gen_vector::resource::Resource::load(&gen_vector::encode(&document).unwrap()).unwrap();
    let assets: gen_app_contract::vector::Assets =
        Arc::from(vec![gen_app_contract::vector::Asset {
            id: gen_app_contract::vector::AssetId::new(1).unwrap(),
            resource,
        }]);
    let template = ui.catalog[0].unwrap();
    for i in 0..8 {
        let id = AppId([100 + i as u8; 32]);
        ui.catalog[i] = Some(CatalogItem { id, ..template });
        let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { request, .. })) =
            ui.open_desktop_window(id, Rect::new(0, 0, 44, 44), i as u64 * 1000)
        else {
            panic!("eight slots");
        };
        let mut s = scene();
        s.nodes[1] = Some(Node {
            id: 2,
            kind: NodeKind::Vector,
            x: 40,
            y: 90,
            width: 64,
            height: 64,
            text: Text::literal("Circle"),
            value: 1,
        });
        assert!(ui.complete_application_vectors(
            id,
            request,
            s,
            Some(assets.clone()),
            i as u64 * 1000 + 1
        ));
    }
    for now in 8000..8040 {
        ui.prepare_vectors(now);
        for slot in 0..8 {
            ui.publish_presentation_vector(
                gen_graphics::ImageId(gen_graphics::ImageId::PRESENTATION_BASE + slot),
                now,
            );
        }
    }
    assert_eq!(gen_app_contract::RESIDENT_CAPACITY, 4);
    assert_eq!(ui.desktop_window_count(), 8);
    assert_eq!(ui.presentation_vector_pixels().count(), 8);
    for window in ui.desktop_windows.owner.windows() {
        let owner = super::super::native_routes::Owner {
            app: window.app,
            artifact: [0; 32],
            generation: 1,
        };
        let mut previous = scene();
        previous.navigation.route = 1;
        for route in 2..=13 {
            let mut next = scene();
            next.navigation = gen_app_contract::scene::Navigation {
                route,
                parent: route - 1,
                change: gen_app_contract::scene::NavigationChange::Push,
            };
            next.chrome.can_go_back = true;
            ui.native_routes.accept(
                owner,
                Some(&previous),
                &next,
                crate::navigation::Spec::default(),
                8050,
                true,
            );
            previous = next;
        }
    }
    assert_eq!(
        ui.workspace
            .presentations()
            .filter(|p| p.resources.as_ref().is_some_and(|r| r.text.owns(p.id))
                || ui.app_text.owns(p.id))
            .count(),
        8
    );
    let bytes = ui.retained_presentation_bytes();
    std::println!("eight-presentation retained_bytes={bytes}");
    assert!(bytes < 8 * 1024 * 1024);
    let maximum = ui.presentation_reservation_required();
    std::println!("eight-presentation with-full-geometry-budget={maximum}");
    assert!(maximum < 8 * 1024 * 1024);
    let shell = Shell::new();
    assert!(ui.desktop_gpu_fits(&shell, 9000));
    let mut commands = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut frame = gen_graphics::SceneFrame::new(&mut commands, 1);
    frame.push(gen_graphics::Command::Begin {
        target: gen_graphics::ImageId::OUTPUT,
        clear: 0,
    });
    let mut canvas = crate::Canvas::recording(&mut frame, crate::WIDTH, crate::HEIGHT).unwrap();
    crate::views::desktop_windows::draw(
        &mut canvas,
        &ui,
        &shell,
        9000,
        crate::Backdrop::Texture(gen_graphics::ImageId::WALLPAPER),
        crate::Backdrop::Texture(gen_graphics::ImageId::FROST),
    );
    let commands = frame.commands().unwrap();
    for image in
        gen_graphics::ImageId::PRESENTATION_BASE..gen_graphics::ImageId::PRESENTATION_BASE + 8
    {
        assert!(
            commands
                .iter()
                .any(|c| matches!(c,gen_graphics::Command::Draw(d) if d.image.0==image))
        );
    }
    ui.revoke_private_content(9100);
    assert_eq!(ui.desktop_window_count(), 0);
    assert_eq!(ui.presentation_vector_pixels().count(), 0);
    assert_eq!(ui.workspace.presentations().count(), 0);
}

#[test]
fn saturated_viewport_delivery_retries_only_the_latest_live_geometry_without_redraw() {
    let mut ui = UiState::new();
    ui.set_window_mode(Mode::Windowed, 0);
    let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { app, request })) =
        ui.open_desktop_window(AppId::Notes, Rect::new(0, 0, 44, 44), 0)
    else {
        panic!("open");
    };
    assert!(ui.complete_application(app, request, scene(), 1));
    let first = ui.take_viewport_request().unwrap();
    let (queue, _receiver) = std::sync::mpsc::sync_channel(1);
    queue.try_send(first).unwrap();
    let std::sync::mpsc::TrySendError::Full(rejected) = queue.try_send(first).unwrap_err() else {
        panic!("full queue");
    };
    ui.presented(800);
    assert!(!ui.needs_frame(800));
    assert!(ui.retry_viewport_request(rejected));
    assert!(!ui.needs_frame(800), "retry only restores pending metadata");
    assert_eq!(ui.take_viewport_request(), Some(first));
    let window = ui.desktop_window(app).unwrap();
    let resize = ui.desktop_window_resize_target(window);
    let (x, y) = (resize.x + 12, resize.y + 12);
    ui.desktop_pointer(x, y, Phase::Down, 900);
    ui.desktop_pointer(x - 24, y - 24, Phase::Move, 920);
    let latest = ui.take_viewport_request().unwrap();
    assert!(
        !ui.retry_viewport_request(first),
        "coalesced revisions never regress"
    );
    assert!(ui.retry_viewport_request(latest));
    assert_eq!(ui.take_viewport_request(), Some(latest));
    assert!(ui.take_viewport_request().is_none());
    ui.desktop_pointer(x, y, Phase::Cancel, 940);
    let restored = ui.take_viewport_request().unwrap();
    assert!(!ui.retry_viewport_request(latest));
    assert!(ui.retry_viewport_request(restored));
    ui.close_task(app, 950);
    assert!(
        !ui.retry_viewport_request(restored),
        "closed windows stay retired"
    );
    let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open {
        request: reopened, ..
    })) = ui.open_desktop_window(app, Rect::new(0, 0, 44, 44), 1000)
    else {
        panic!("reopen");
    };
    assert!(ui.complete_application(app, reopened, scene(), 1001));
    assert!(!ui.retry_viewport_request(restored));
    let current = ui.take_viewport_request().unwrap();
    ui.lock_prompt(1002);
    assert!(!ui.retry_viewport_request(current));
}

#[test]
fn saturated_scroll_delivery_cannot_rearm_an_old_offset_or_viewport_revision() {
    use gen_app_contract::scene::ScrollWindow;
    let mut ui = UiState::new();
    ui.set_window_mode(Mode::Windowed, 0);
    let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { app, request })) =
        ui.open_desktop_window(AppId::Notes, Rect::new(0, 0, 44, 44), 0)
    else {
        panic!("open");
    };
    assert!(ui.complete_application(app, request, scene(), 1));
    let metrics = ui.take_viewport_request().unwrap().viewport;
    assert!(ui.complete_application(
        app,
        request,
        AppScene {
            viewport: Some(metrics),
            scroll: Some(ScrollWindow {
                offset: 0,
                window_start: 0,
                content_height: 1600
            }),
            ..scene()
        },
        2
    ));
    ui.presented(800);
    let area = ui.desktop_layout(app).unwrap();
    let (x, y) = (area.content.x + 180, area.content.y + 180);
    ui.desktop_pointer(x, y, Phase::Down, 900);
    ui.desktop_pointer(x, y - 90, Phase::Move, 920);
    let first = ui.take_scroll_request().unwrap();
    let (queue, _receiver) = std::sync::mpsc::sync_channel(1);
    queue.try_send(first).unwrap();
    let std::sync::mpsc::TrySendError::Full(rejected) = queue.try_send(first).unwrap_err() else {
        panic!("full queue");
    };
    assert!(ui.retry_scroll_request(rejected));
    assert_eq!(ui.take_scroll_request(), Some(first));
    ui.desktop_pointer(x, y - 130, Phase::Move, 940);
    let latest = ui.take_scroll_request().unwrap();
    assert!(!ui.retry_scroll_request(first));
    assert!(ui.retry_scroll_request(latest));
    assert_eq!(ui.take_scroll_request(), Some(latest));
    ui.desktop_pointer(x, y - 130, Phase::Up, 960);
    let window = ui.desktop_window(app).unwrap();
    let mut bounds = window.bounds;
    bounds.width -= 16;
    ui.desktop_windows.owner.place(app, bounds);
    ui.queue_desktop_viewport(app);
    let changed = ui.take_viewport_request().unwrap();
    assert!(changed.viewport.revision > latest.viewport_revision);
    assert!(!ui.retry_scroll_request(latest));
    let slot = ui
        .desktop_windows
        .viewports
        .iter_mut()
        .flatten()
        .find(|slot| slot.value.app == app)
        .unwrap();
    slot.scroll = Some((latest.offset, false));
    assert!(
        !ui.retry_scroll_request(latest),
        "even identical offsets need the current viewport"
    );
    let current = ScrollRequest {
        viewport_revision: changed.viewport.revision,
        ..latest
    };
    assert!(ui.retry_scroll_request(current));
    assert_eq!(ui.take_scroll_request(), Some(current));
    ui.close_task(app, 980);
    assert!(!ui.retry_scroll_request(current));
}

#[test]
fn unfocused_svg_owns_its_idle_deadline_and_one_presentation_obligation() {
    let mut ui = UiState::new();
    ui.set_window_mode(Mode::Windowed, 0);
    let document = gen_vector::compiler::compile(
        r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="red"/></svg>"#,
    )
    .unwrap();
    let resource =
        gen_vector::resource::Resource::load(&gen_vector::encode(&document).unwrap()).unwrap();
    let assets: gen_app_contract::vector::Assets =
        Arc::from(vec![gen_app_contract::vector::Asset {
            id: gen_app_contract::vector::AssetId::new(1).unwrap(),
            resource,
        }]);
    let mut first_request = 0;
    for (app, now) in [(AppId::Notes, 0), (AppId::Atlas, 10)] {
        let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { request, .. })) =
            ui.open_desktop_window(app, Rect::new(0, 0, 44, 44), now)
        else {
            panic!("open");
        };
        let mut content = scene();
        if app == AppId::Notes {
            first_request = request;
            content.nodes[1] = Some(Node {
                id: 2,
                kind: NodeKind::Vector,
                x: 40,
                y: 90,
                width: 64,
                height: 64,
                text: Text::EMPTY,
                value: 1,
            });
        }
        assert!(ui.complete_application_vectors(
            app,
            request,
            content,
            (app == AppId::Notes).then(|| assets.clone()),
            now + 1
        ));
    }
    assert!(
        !ui.vectors.owns(AppId::Notes),
        "SVG belongs to an unfocused retained owner"
    );
    ui.prepare_vectors(1000);
    assert_eq!(ui.vector_deadline(), Some(1001));
    assert_eq!(ui.presentation_deadline(), Some(1001));
    ui.minimize_desktop_window(AppId::Notes, 1002);
    assert_eq!(ui.vector_deadline(), None);
    ui.prepare_vectors(1002);
    ui.cancel_transition(AppId::Notes);
    assert!(ui.desktop_windows.owner.focus(AppId::Notes));
    let image = ui.presentation_vector_image(AppId::Notes);
    ui.presented(1100);
    let mut committed = false;
    for now in 1100..1140 {
        ui.prepare_vectors(now);
        committed |= ui.publish_presentation_vector(image, now);
    }
    assert!(committed);
    assert!(
        ui.needs_frame(1140),
        "new SVG pixels require a real presentation"
    );
    ui.presented(1140);
    assert!(
        !ui.needs_frame(1140),
        "the obligation is cleared by presentation"
    );
    assert_eq!(
        ui.vector_deadline(),
        None,
        "static completed SVG has no polling wake"
    );
    // Start another bounded source job; its deadline disappears immediately
    // when the window leaves the canvas, closes, or the session locks.
    let mut changed = scene();
    changed.nodes[1] = Some(Node {
        id: 3,
        kind: NodeKind::Vector,
        x: 40,
        y: 90,
        width: 64,
        height: 64,
        text: Text::EMPTY,
        value: 1,
    });
    assert!(ui.complete_application_vectors(
        AppId::Notes,
        first_request,
        changed,
        Some(assets),
        1150
    ));
    ui.prepare_vectors(1150);
    assert_eq!(ui.vector_deadline(), Some(1151));
    ui.screen = Screen::Applications;
    assert_eq!(ui.vector_deadline(), None);
    ui.prepare_vectors(1151);
    ui.screen = Screen::Home;
    ui.prepare_vectors(1152);
    assert!(ui.vector_deadline().is_some());
    ui.close_task(AppId::Notes, 1153);
    assert_eq!(ui.vector_deadline(), None);
    ui.lock_prompt(1154);
    assert_eq!(ui.presentation_deadline(), None);
}
