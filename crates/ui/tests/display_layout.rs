//! Run unchanged for classic, tall phone and the maximum logical-height builds.
use gen_app_contract::AppId;
use gen_hal::display::ACTIVE;
use gen_shell::Shell;
use gen_ui::{
    Action, FrameDamage, Modal, Phase, Renderer, Screen, UiState,
    keyboard::{Layer, layout as keys},
    layout,
};

#[test]
fn anchors_keep_touch_sizes_and_use_the_available_height() {
    assert_eq!(keys::PANEL.y + keys::PANEL.h, gen_ui::HEIGHT as i32);
    assert_eq!(layout::dock(0).y + 72, gen_ui::HEIGHT as i32 - 20);
    assert_eq!(layout::CENTER.y + 56, gen_ui::HEIGHT as i32 / 2 - 16);
    let apps = gen_ui::launcher_space::LauncherLayout::new(2048, 0);
    assert_eq!(layout::APPS_VIEWPORT, apps.apps_viewport());
    assert_eq!(
        layout::APPS_VIEWPORT.y + layout::APPS_VIEWPORT.h,
        gen_ui::HEIGHT as i32 - 24,
        "catalogue uses the former favorites band"
    );
    assert_eq!(
        layout::WIDGET_VIEWPORT.y + layout::WIDGET_VIEWPORT.h,
        gen_ui::HEIGHT as i32 - 24
    );
    assert_eq!(
        (gen_ui::PIXELS + gen_ui::CACHE_PIXELS) * 4,
        ACTIVE.compositor_bytes()
    );
    for i in 0..keys::KEY_COUNT {
        let (_, r) = keys::key(i, Layer::Letters).unwrap();
        assert!(keys::PANEL.contains(r.x, r.y));
        assert!(keys::PANEL.contains(r.x + r.w - 1, r.y + r.h - 1));
    }
    let mut ui = UiState::new();
    let shell = Shell::new();
    let dock = ui.launcher_layout(0).communication;
    assert_eq!(
        layout::hit(&ui, &shell, dock.x + 36, dock.y + 36),
        Some(Action::Communication(
            gen_app_contract::communication::Tab::Contacts
        ))
    );
    ui.navigate(Screen::Applications, 0);
    assert_eq!(layout::hit(&ui, &shell, 240, gen_ui::HEIGHT as i32), None);
    assert_eq!(layout::close(Modal::Controls).w, 0);
    ui.open(Modal::Controls, 300);
    let bottom = gen_ui::HEIGHT as i32 - 12;
    assert_eq!(
        layout::hit_at(&ui, &shell, 240, bottom, 1000),
        None,
        "there is no hidden close button in the swipe-only footer"
    );
    assert_eq!(
        ui.controls_extent(1000),
        gen_ui::HEIGHT as i32 - layout::HEADER_HEIGHT
    );
}

#[test]
fn moved_launcher_and_bottom_keyboard_remain_immediately_interactive() {
    let mut ui = UiState::new();
    let shell = Shell::new();
    let c = layout::CENTER;
    for now in [0, 80] {
        ui.pointer(c.x + 56, c.y + 56, Phase::Down, &shell, now);
        ui.pointer(c.x + 56, c.y + 56, Phase::Up, &shell, now + 20);
    }
    assert!(ui.search_active());
    assert_eq!(ui.modal(), None);
    let (_, r) = keys::key(0, Layer::Letters).unwrap();
    ui.pointer(r.x + 23, r.y + 27, Phase::Down, &shell, 600);
    assert_eq!(ui.pointer(r.x + 23, r.y + 27, Phase::Up, &shell, 620), None);
    assert_eq!(ui.query().as_str(), "a");
    let preview = ui.keyboard().preview(630).unwrap();
    assert!(preview.rect.y < r.y);
    assert!(layout::CONTENT.contains(preview.rect.x, preview.rect.y));
    assert!(ui.keyboard().preview(1070).is_none());
    ui.navigate(Screen::Home, 1200);
    let r = ui.launcher_layout(1600).communication;
    ui.pointer(r.x + 36, r.y + 36, Phase::Down, &shell, 1600);
    assert!(matches!(
        ui.pointer(r.x + 36, r.y + 36, Phase::Up, &shell, 1620),
        Some(gen_ui::Effect::Communication(_))
    ));
    assert_eq!(ui.modal(), Some(Modal::Communication));
}

#[test]
fn expanded_canvas_rendering_and_idle_damage_preserve_buffer_guards() {
    let mut cache = vec![0xdeadbeef; gen_ui::CACHE_PIXELS + 1];
    let mut pixels = vec![0xdeadbeef; gen_ui::PIXELS + 1];
    let mut renderer = Renderer::new(&mut cache[..gen_ui::CACHE_PIXELS]).unwrap();
    let shell = Shell::new();
    let mut ui = UiState::new();
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 0),
        Some(FrameDamage::Full)
    );
    let before = pixels.clone();
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 1000),
        Some(FrameDamage::Full)
    );
    for (i, (old, new)) in before.iter().zip(&pixels).take(gen_ui::PIXELS).enumerate() {
        if !gen_ui::LENS_DAMAGE.contains((i % gen_ui::WIDTH) as i32, (i / gen_ui::WIDTH) as i32) {
            assert_eq!(old, new);
        }
    }
    for (i, screen) in [
        Screen::Home,
        Screen::Widgets,
        Screen::Applications,
        Screen::Settings,
        Screen::Privacy,
    ]
    .into_iter()
    .enumerate()
    {
        ui.navigate(screen, 2000 + i as u64 * 1000);
        renderer.render(&mut pixels, &mut ui, &shell, 2500 + i as u64 * 1000);
    }
    for (i, action) in [
        Action::InspectApp(AppId::Atlas),
        Action::InspectPermission(AppId::Atlas, gen_policy::Resource::Microphone),
        Action::PrivacySystem,
    ]
    .into_iter()
    .enumerate()
    {
        let now = 7000 + i as u64 * 1000;
        ui.activate(action, now);
        renderer.render(&mut pixels, &mut ui, &shell, now + 300);
    }
    for (i, modal) in [
        Action::Open(Modal::Controls),
        Action::Search,
        Action::Open(Modal::Preferences),
    ]
    .into_iter()
    .enumerate()
    {
        ui.activate(modal, 10000 + i as u64 * 1000);
        renderer.render(&mut pixels, &mut ui, &shell, 10500 + i as u64 * 1000);
    }
    assert_eq!(pixels[gen_ui::PIXELS], 0xdeadbeef);
    assert_eq!(cache[gen_ui::CACHE_PIXELS], 0xdeadbeef);
}
