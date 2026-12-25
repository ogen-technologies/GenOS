use gen_app_contract::{AppError, AppId, Resource, Text, scene::*};
use gen_builtin_apps::{Kind, Services, handle};
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_ui::{Action, Effect, Font, Modal, UiState, layout};
use gen_uix::{Bounds as B, View};

#[derive(Default)]
struct Store(Option<Vec<u8>>);
impl Services for Store {
    fn read(&mut self, out: &mut [u8]) -> Result<usize, AppError> {
        let b = self.0.as_ref().ok_or(AppError::NotFound)?;
        out[..b.len()].copy_from_slice(b);
        Ok(b.len())
    }
    fn write(&mut self, b: &[u8]) -> Result<(), AppError> {
        self.0 = Some(b.to_vec());
        Ok(())
    }
    fn resource(&mut self, _: Resource) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
}

#[test]
fn adaptive_editor_and_bottom_actions_share_drawing_and_hit_geometry() {
    let mut scene = AppScene::default();
    let mut view = View::new(&mut scene, "Test");
    view.editor(1, B::new(24, 108, 432, 400).stretch(), "Texte");
    view.action(
        2,
        B::new(204, 532, 72, 72).bottom(),
        gen_uix::Symbol::Check,
        gen_uix::Tone::Accent,
        "Valider",
    );
    view.finish().unwrap();
    let editor = scene.nodes[0].unwrap();
    let action = scene.nodes[1].unwrap();
    for height in [800, 960, 1066, 1280] {
        let area = layout::application::AppLayout::new(height, scene.chrome);
        let e = area.rect(&editor, 0);
        let a = area.rect(&action, 0);
        assert_eq!(e.y, 236);
        assert_eq!(e.h, height - 400);
        assert_eq!(a.y + a.h, height - 68);
        assert_eq!((a.w, a.h), (72, 72));
    }
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.open(Modal::Application(AppId::Notes), 0);
    ui.show_application(AppId::Notes, scene, 0);
    let a = ui.application_layout().rect(&action, 0);
    assert_eq!(
        layout::hit(&ui, &shell, a.x + 36, a.y + 36),
        Some(Action::AppEvent(AppId::Notes, AppEvent::Activate(2)))
    );
    assert_eq!(
        layout::hit(&ui, &shell, a.x + 1, a.y + 1),
        None,
        "a circular action has no square corner target"
    );
    assert_eq!(
        layout::hit(&ui, &shell, 200, 280),
        Some(Action::FocusApplication(1))
    );
}

#[test]
fn phone_focus_selects_numbers_filters_input_and_is_cleared_with_its_scene() {
    let mut store = Store::default();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.open(Modal::Application(AppId::Phone), 0);
    ui.show_application(
        AppId::Phone,
        handle(Kind::Phone, AppEvent::Start, &mut store),
        0,
    );
    ui.activate(Action::FocusApplication(1), 1);
    assert_eq!(ui.keyboard().layer(), gen_ui::keyboard::Layer::Numbers);
    for c in ['a', 'é', '\n'] {
        assert_eq!(ui.key(KeyCode::Character(c), 10), None);
    }
    assert_eq!(
        ui.key(KeyCode::Character('+'), 20),
        Some(Effect::AppEvent(
            AppId::Phone,
            AppEvent::TextChanged(1, Text::literal("+"))
        ))
    );
    for i in 1..32 {
        assert!(ui.key(KeyCode::Character('1'), 20 + i).is_some());
    }
    assert_eq!(ui.key(KeyCode::Character('2'), 60), None);
    ui.show_application(AppId::Phone, AppScene::default(), 100);
    assert!(!ui.keyboard().visible());
    assert_eq!(ui.key(KeyCode::Character('2'), 110), None);
}

#[test]
fn wrapping_and_caret_are_utf8_safe_even_when_one_glyph_exceeds_width() {
    let text = "Écrire une idée pour demain et réserver le déjeuner.";
    for width in [1, 80, 200, 396] {
        let mut remaining = text;
        while !remaining.is_empty() {
            let end = layout::application::line_end(remaining, width, Font::Body);
            assert!(end > 0 && remaining.is_char_boundary(end));
            remaining = &remaining[end..];
        }
        for cursor in 0..=text.len() {
            let (x, y) = layout::application::caret(text, cursor, width);
            assert!(x >= 0 && y >= 0);
        }
    }
    assert!(layout::application::caret(text, text.len(), 100).1 > 0);
    assert_eq!(layout::application::caret("", 0, 100), (0, 0));
}

#[test]
fn real_native_scenes_keyboard_and_controls_fit_the_gpu_command_budget() {
    use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
    use gen_ui::gpu_scene::SceneRenderer;
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut renderer = SceneRenderer::default();
    for kind in [
        Kind::Atlas,
        Kind::Camera,
        Kind::Notes,
        Kind::Phone,
        Kind::Contacts,
        Kind::Messages,
    ] {
        let mut store = Store::default();
        if kind == Kind::Contacts {
            for _ in 0..8 {
                handle(kind, AppEvent::Activate(31), &mut store);
                handle(
                    kind,
                    AppEvent::TextChanged(1, Text::new(&"M".repeat(96)).unwrap()),
                    &mut store,
                );
                handle(
                    kind,
                    AppEvent::TextChanged(2, Text::literal("0612345678")),
                    &mut store,
                );
                handle(kind, AppEvent::Activate(30), &mut store);
            }
        } else if matches!(kind, Kind::Notes | Kind::Messages) {
            handle(
                kind,
                AppEvent::TextChanged(
                    if kind == Kind::Notes { 1 } else { 2 },
                    Text::new(&"M".repeat(96)).unwrap(),
                ),
                &mut store,
            );
        }
        let scene = handle(kind, AppEvent::Resume, &mut store);
        assert!(
            !scene
                .nodes
                .iter()
                .flatten()
                .any(|n| n.text.as_str() == "Interface indisponible")
        );
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::ReducedMotion, 0);
        ui.open(Modal::Application(kind.id()), 0);
        ui.show_application(kind.id(), scene, 0);
        for state in 0..3 {
            if state == 1 {
                if let Some(input) = scene.nodes.iter().flatten().find(|n| n.kind.input()) {
                    ui.activate(Action::FocusApplication(input.id), 100);
                }
            } else if state == 2 {
                ui.open(Modal::Controls, 200);
            }
            let mut frame = SceneFrame::new(&mut arena, 1);
            renderer.render(&mut frame, &mut ui, &shell, 500 + state * 1000, 4);
            assert!(
                frame.commands().is_ok(),
                "native {kind:?}, state {state} exceeded its budget"
            );
        }
    }
}
