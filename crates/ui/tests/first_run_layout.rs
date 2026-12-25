//! Also run with the supported adaptive display profiles. All input coordinates
//! come from the same geometry used by rendering, including keyboard movement.
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_system::{
    account::Session,
    credential::Method,
    setup::{BootPhase, Projection, Settings},
};
use gen_ui::{Phase, UiState, gpu_scene::SceneRenderer, layout::setup as g};

#[test]
fn setup_pages_and_keyboard_fit_the_gpu_budget_at_each_animation_frame() {
    let shell = Shell::new();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut peak = 0;
    for reduced in [false, true] {
        let mut settings = Settings::DEFAULT;
        settings.reduced_motion = reduced;
        settings.high_contrast = reduced;
        let projection = |phase| Projection {
            phase,
            settings,
            method: Method::Pin,
            session: Session::Guest,
            retry_after_seconds: 0,
            cloud_available: false,
        };
        let mut ui = UiState::new();
        let mut renderer = SceneRenderer::default();
        ui.system_projection(projection(BootPhase::FirstRun), 0);
        for page in 0..6 {
            let now = 1000 + page * 1000;
            for offset in (0..=320).step_by(40) {
                let mut frame = SceneFrame::new(&mut arena, 1);
                renderer.render(&mut frame, &mut ui, &shell, now + offset, 4);
                peak = peak.max(frame.commands().expect("bounded setup scene").len());
            }
            if page == 2 {
                let x = g::KEYBOARD_SAMPLE.x + 30;
                let y = g::KEYBOARD_SAMPLE.y + 25 + g::body_offset(0);
                ui.pointer(x, y, Phase::Down, &shell, now + 400);
                ui.pointer(x, y, Phase::Up, &shell, now + 420);
                assert!(ui.keyboard().visible());
                for progress in [0, 256, 512, 768, 1024] {
                    let footer = g::next_at(progress);
                    assert!(
                        footer.y
                            >= g::KEYBOARD_SAMPLE.y
                                + g::KEYBOARD_SAMPLE.h
                                + g::body_offset(progress)
                    );
                    assert!(footer.y + footer.h <= gen_ui::HEIGHT as i32);
                }
            }
            ui.key(KeyCode::Enter, now + 600);
        }
        ui.system_projection(projection(BootPhase::Resume), 8000);
        ui.setup_recovery(&[b'a'; 72]);
        ui.key(KeyCode::Enter, 8500);
        for offset in (0..=320).step_by(16) {
            let mut frame = SceneFrame::new(&mut arena, 1);
            renderer.render(&mut frame, &mut ui, &shell, 8500 + offset, 4);
            peak = peak.max(
                frame
                    .commands()
                    .expect("bounded secure keyboard scene")
                    .len(),
            );
        }
        assert!(ui.keyboard().context().sensitive);
    }
    eprintln!(
        "setup GPU peak: {peak}/{MAX_COMMANDS} commands, logical height {}",
        gen_ui::HEIGHT
    );
}
