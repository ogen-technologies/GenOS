use gen_app_contract::{
    AppId, Text,
    scene::{AppEvent, AppScene, Node, NodeKind, ViewChrome, Visibility},
};
use gen_graphics::{Command, ImageId, MAX_COMMANDS, Primitive, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, CACHE_PIXELS, Effect, Modal, PIXELS, Phase, Rect, Renderer, UiState, layout};

fn scene(header: Visibility, titlebar: Visibility) -> AppScene {
    let mut scene = AppScene {
        chrome: ViewChrome {
            can_go_back: false,
            system_header: header,
            titlebar,
        },
        ..AppScene::default()
    };
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Button,
        x: 244,
        y: 0,
        width: 44,
        height: 44,
        text: Text::literal("+"),
        value: 0,
    });
    scene.nodes[1] = Some(Node {
        id: 2,
        kind: NodeKind::TextArea,
        x: 24,
        y: 90,
        width: 432,
        height: 430,
        text: Text::literal("Écrire"),
        value: gen_app_contract::scene::style::STRETCH,
    });
    scene.nodes[2] = Some(Node {
        id: 3,
        kind: NodeKind::Action,
        x: 204,
        y: 560,
        width: 64,
        height: 64,
        text: Text::literal("Valider"),
        value: gen_app_contract::scene::style::Symbol::Check as u16
            | gen_app_contract::scene::style::BOTTOM,
    });
    scene.validate().unwrap();
    scene
}
// The fixture retains several UI states alongside the CPU renderer. Keep the
// long-lived test owners on the heap rather than copying
// entire states through tuple return slots on the default test-thread stack.
fn setup(scene: AppScene) -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.activate(Action::Launch(AppId::Notes), 10);
    ui.show_application(AppId::Notes, scene, 20);
    (shell, ui)
}
fn frame(ui: &mut UiState, shell: &Shell, now: u64) -> Vec<Command> {
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut commands, 1);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut frame, ui, shell, now, 4);
    frame.commands().unwrap().to_vec()
}

#[test]
fn all_chrome_modes_share_safe_geometry_for_nodes_anchors_and_keyboard() {
    for header in [Visibility::Visible, Visibility::Hidden] {
        for titlebar in [Visibility::Visible, Visibility::Hidden] {
            let scene = scene(header, titlebar);
            for height in [800, 960, 1066, 1280] {
                let area = layout::application::AppLayout::new(height, scene.chrome);
                let top = if header == Visibility::Visible { 64 } else { 0 };
                assert_eq!(area.insets.top, top);
                assert_eq!(
                    area.content.y,
                    i32::from(top)
                        + if titlebar == Visibility::Visible {
                            64
                        } else {
                            0
                        }
                );
                assert_eq!(area.content.y + area.content.h, height - 32);
                assert_eq!(
                    area.close(gen_desktop::Handedness::Right).is_some(),
                    titlebar == Visibility::Visible
                );
                let footer = area.rect(&scene.nodes[2].unwrap(), 0);
                assert_eq!(footer.y + footer.h, height - 48);
                let editor = area.rect(&scene.nodes[1].unwrap(), 0);
                assert_eq!(editor.y + editor.h, height - 152);
            }
            let (shell, mut ui) = setup(scene);
            let button = ui.application_layout().rect(&scene.nodes[0].unwrap(), 0);
            assert_eq!(
                layout::hit(&ui, &shell, button.x + 22, button.y + 22),
                Some(Action::AppEvent(AppId::Notes, AppEvent::Activate(1)))
            );
            ui.activate(Action::FocusApplication(2), 100);
            assert!(ui.keyboard().visible());
            frame(&mut ui, &shell, 120);
            assert_eq!(ui.header_visible(), header == Visibility::Visible);
        }
    }
}

#[test]
fn visible_header_owns_taps_and_swipes_and_controls_restore_the_application() {
    let (shell, mut ui) = setup(scene(Visibility::Visible, Visibility::Hidden));
    assert!(ui.header_visible() && ui.header_interactive());
    assert!(matches!(
        layout::hit(&ui, &shell, 266, 30),
        Some(Action::Control(_))
    ));
    ui.pointer(120, 30, Phase::Down, &shell, 1000);
    ui.pointer(120, 30, Phase::Up, &shell, 1040);
    assert_eq!(ui.modal(), Some(Modal::Application(AppId::Notes)));
    ui.pointer(120, 30, Phase::Down, &shell, 1100);
    ui.pointer(120, 250, Phase::Move, &shell, 1220);
    ui.pointer(120, 700, Phase::Up, &shell, 1320);
    assert_eq!(ui.modal(), Some(Modal::Controls));
    assert!(ui.header_visible());
    assert_eq!(ui.covered_modal(), Some(Modal::Application(AppId::Notes)));
    // An app cannot remove the system header while the system panel is open.
    ui.show_application(
        AppId::Notes,
        scene(Visibility::Hidden, Visibility::Hidden),
        1400,
    );
    assert!(ui.header_visible() && ui.header_interactive());
    ui.close(1500);
    assert_eq!(ui.modal(), Some(Modal::Application(AppId::Notes)));
    assert!(!ui.header_visible());
}

#[test]
fn hidden_header_releases_the_top_area_but_never_disables_system_navigation() {
    let (shell, mut ui) = setup(scene(Visibility::Hidden, Visibility::Hidden));
    assert!(!ui.header_visible() && !ui.header_interactive());
    assert_eq!(
        layout::hit(&ui, &shell, 266, 22),
        Some(Action::AppEvent(AppId::Notes, AppEvent::Activate(1)))
    );
    ui.pointer(266, 22, Phase::Down, &shell, 1000);
    assert_eq!(
        ui.pointer(266, 22, Phase::Up, &shell, 1040),
        Some(Effect::AppEvent(AppId::Notes, AppEvent::Activate(1)))
    );
    ui.pointer(120, 30, Phase::Down, &shell, 1100);
    ui.pointer(120, 250, Phase::Move, &shell, 1200);
    ui.pointer(120, 250, Phase::Up, &shell, 1240);
    assert_eq!(ui.modal(), Some(Modal::Application(AppId::Notes)));
    let bottom = gen_ui::HEIGHT as i32 - 3;
    ui.pointer(240, bottom, Phase::Down, &shell, 1500);
    ui.pointer(240, bottom - 150, Phase::Move, &shell, 1540);
    ui.pointer(240, bottom - 150, Phase::Up, &shell, 1600);
    frame(&mut ui, &shell, 1900);
    assert_eq!(ui.modal(), None);
    assert!(ui.header_visible());
}

#[test]
fn changing_chrome_cancels_previous_targets_and_security_restores_system_chrome() {
    let (shell, mut ui) = setup(scene(Visibility::Visible, Visibility::Hidden));
    ui.pointer(266, 86, Phase::Down, &shell, 1000);
    ui.show_application(
        AppId::Notes,
        scene(Visibility::Hidden, Visibility::Hidden),
        1020,
    );
    assert_eq!(ui.pointer(266, 22, Phase::Up, &shell, 1040), None);
    ui.open(Modal::Unlock, 1100);
    assert!(ui.header_visible());
    assert!(!ui.header_interactive());
    ui.clear_private_view(1200);
    assert!(ui.header_visible());
}

#[test]
fn backgrounds_fill_the_entire_window_and_system_chrome_is_composed_last() {
    assert_eq!(layout::tasks::WINDOW, layout::CANVAS);
    for header in [Visibility::Visible, Visibility::Hidden] {
        let (shell, mut ui) = setup(scene(header, Visibility::Hidden));
        let commands = frame(&mut ui, &shell, 1000);
        let background = commands
            .iter()
            .position(|command| {
                matches!(command, Command::Draw(d)
                if d.primitive == Primitive::Rounded
                    && d.bounds == layout::CANVAS
                    && d.alpha == 255
                    && d.top != d.bottom
                    && d.parameters == [0; 6])
            })
            .expect("a complete window owns its opaque gradient before system chrome");
        let header_logo = commands
            .iter()
            .position(|command| matches!(command, Command::Draw(d) if d.image == ImageId::LOGO));
        if header == Visibility::Visible {
            assert!(header_logo.unwrap() > background);
        } else {
            assert_eq!(header_logo, None);
        }
        let mut cache = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        let mut home = Box::new(UiState::new());
        renderer.render(&mut pixels, &mut home, &shell, 2000);
        let before = pixels.clone();
        renderer.render(&mut pixels, &mut ui, &shell, 2000);
        for y in [1, gen_ui::HEIGHT - 1] {
            assert_ne!(
                pixels[y * gen_ui::WIDTH + 2],
                before[y * gen_ui::WIDTH + 2],
                "app background must extend behind header and navigation area"
            );
        }
    }
}

#[test]
fn animated_windows_sample_the_full_surface_and_reach_the_exact_native_endpoint() {
    let (shell, mut ui) = setup(scene(Visibility::Visible, Visibility::Visible));
    ui.activate(Action::ReducedMotion, 500);
    ui.activate(Action::Home, 600);
    let commands = frame(&mut ui, &shell, 680);
    assert!(commands.iter().any(|command| matches!(command, Command::Draw(d) if d.image == ImageId::SCENE && d.source == layout::CANVAS && d.bounds != layout::CANVAS)));
    assert!(commands.iter().any(|command| matches!(command, Command::Draw(d) if d.image == ImageId::LOGO && d.bounds == layout::HEADER_LOGO)));
    assert_ne!(layout::CONTENT, Rect::new(0, 0, 480, gen_ui::HEIGHT as i32));
}

#[test]
fn fullscreen_animation_and_settled_view_have_identical_pixels() {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    for header in [Visibility::Visible, Visibility::Hidden] {
        let mut ui = Box::new(UiState::new());
        ui.sync_applications(&shell);
        ui.activate(Action::Launch(AppId::Notes), 1000);
        ui.show_application(AppId::Notes, scene(header, Visibility::Hidden), 1001);
        let mut cache = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        // The easing has reached the full integer rectangle, while the window
        // still uses its cached transition surface for this last frame.
        renderer.render(&mut pixels, &mut ui, &shell, 1319);
        let composite = pixels.clone();
        renderer.render(&mut pixels, &mut ui, &shell, 1320);
        assert_eq!(
            pixels, composite,
            "switching to the live app must not reveal an old header or a bottom strip"
        );
    }
}
