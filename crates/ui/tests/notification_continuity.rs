use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Renderer, UiState, gpu_scene::SceneRenderer};

#[test]
fn notification_replacement_and_expiry_reuse_optical_source_and_restore_exact_pixels() {
    for mode in [
        gen_system::graphics::Mode::Maximum,
        gen_system::graphics::Mode::Balanced,
        gen_system::graphics::Mode::Low,
    ] {
        check_notification(mode);
    }
}

fn check_notification(mode: gen_system::graphics::Mode) {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(gen_ui::Action::GraphicsMode(mode), 0);
    let mut gpu = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut cpu = Renderer::new(&mut cache).unwrap();
    gpu.render(
        &mut SceneFrame::new(&mut arena, 1),
        &mut ui,
        &shell,
        1000,
        4,
    );
    cpu.render(&mut pixels, &mut ui, &shell, 1000);
    let original = pixels.clone();
    let builds = gpu.application_builds;
    let blurs = gpu.blurs;
    for (now, message) in [(1100, "État actualisé."), (1200, "Réglage appliqué.")] {
        ui.notify(message, now);
        assert!(ui.needs_frame(now));
        gpu.render(&mut SceneFrame::new(&mut arena, 1), &mut ui, &shell, now, 4);
        cpu.render(&mut pixels, &mut ui, &shell, now);
        assert!(pixels != original);
        assert_eq!(gpu.application_builds, builds);
        assert_eq!(gpu.blurs, blurs);
    }
    assert!(ui.needs_frame(4001));
    gpu.render(
        &mut SceneFrame::new(&mut arena, 1),
        &mut ui,
        &shell,
        4001,
        4,
    );
    cpu.render(&mut pixels, &mut ui, &shell, 4001);
    let mut clean_ui = UiState::new();
    clean_ui.activate(gen_ui::Action::GraphicsMode(mode), 0);
    let mut clean_cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut clean_pixels = vec![0; gen_ui::PIXELS];
    Renderer::new(&mut clean_cache)
        .unwrap()
        .render(&mut clean_pixels, &mut clean_ui, &shell, 4001);
    let differences: Vec<_> = pixels
        .iter()
        .zip(&clean_pixels)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .take(10)
        .map(|(i, (a, b))| (i % gen_ui::WIDTH, i / gen_ui::WIDTH, a, b))
        .collect();
    assert!(
        pixels == clean_pixels,
        "expired notice must match a fresh render at the same time: {differences:?}"
    );
    assert_eq!(gpu.application_builds, builds);
    assert_eq!(gpu.blurs, blurs);
    ui.notify("État actualisé.", 4100);
    ui.lock_prompt(4101);
    gpu.render(
        &mut SceneFrame::new(&mut arena, 2),
        &mut ui,
        &shell,
        4101,
        4,
    );
    cpu.render(&mut pixels, &mut ui, &shell, 4101);
    assert!(ui.session_covered());
    assert!(gen_ui::layout::notice(&ui, 4101).is_none());
}
