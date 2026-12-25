#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;

use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_hal::{KeyCode, SystemButton};
use gen_shell::Shell;
use gen_system::{
    credential::Method,
    graphics::Mode,
    setup::{BootPhase, Projection, Settings},
};
use gen_ui::{
    AuthenticationStatus, DeviceScreen, Effect, Phase, Renderer, UiState, layout::setup as g,
};

fn projection(phase: BootPhase, mode: Mode) -> Projection {
    Projection {
        phase,
        method: Method::Pattern,
        settings: Settings {
            graphics: mode,
            ..Settings::DEFAULT
        },
        ..Projection::LOADING
    }
}
fn challenge(mode: Mode) -> UiState {
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Locked, mode), 0);
    ui.key(KeyCode::Enter, 100);
    ui
}
fn submit(ui: &mut UiState, shell: &Shell, nodes: &[u8], at: u64) -> Option<Effect> {
    let offset = ui.lock_layout(at).tool_offset_y;
    let point = |node| {
        let (x, y) = g::pattern_node(node);
        (x, y + offset)
    };
    let (x, y) = point(nodes[0]);
    assert_eq!(ui.pointer(x, y, Phase::Down, shell, at - 100), None);
    for (i, &node) in nodes[1..].iter().enumerate() {
        let (x, y) = point(node);
        assert_eq!(
            ui.pointer(x, y, Phase::Move, shell, at - 90 + i as u64 * 10),
            None
        );
    }
    let (x, y) = point(*nodes.last().unwrap());
    ui.pointer(x, y, Phase::Up, shell, at)
}

#[test]
fn pending_is_continuous_and_never_authenticates_without_the_trusted_result() {
    let shell = Shell::new();
    let mut ui = challenge(Mode::Maximum);
    assert_eq!(
        submit(&mut ui, &shell, &[0, 2, 5, 3], 1000),
        Some(Effect::Unlock)
    );
    assert_eq!(ui.device_screen(), DeviceScreen::Opening);
    assert_eq!(ui.authentication_feedback(1000).unwrap().collapse, 0);
    let mut previous = 0;
    for now in (1000..=1260).step_by(10) {
        let p = ui.authentication_feedback(now).unwrap();
        assert_eq!(p.status, AuthenticationStatus::Checking);
        assert!(p.collapse >= previous && p.collapse <= 1024);
        previous = p.collapse;
    }
    assert_eq!(previous, 1024);
    assert_eq!(ui.device_screen(), DeviceScreen::Opening);
    assert!(ui.session_covered() && ui.animating(9000));
    assert_eq!(ui.key(KeyCode::Enter, 9000), None);
    assert_eq!(ui.take_system_secrets().0.as_bytes(), [0, 1, 2, 5, 4, 3]);
    assert!(ui.take_system_secrets().0.as_bytes().is_empty());
}

#[test]
fn fast_success_keeps_the_current_pose_and_confirmed_arrival_is_idempotent() {
    let shell = Shell::new();
    let mut ui = challenge(Mode::Maximum);
    submit(&mut ui, &shell, &[0, 2, 5, 3], 1000);
    ui.take_system_secrets();
    let before = ui.authentication_feedback(1020).unwrap().collapse;
    ui.system_projection(projection(BootPhase::Ready, Mode::Maximum), 1020);
    assert_eq!(ui.device_screen(), DeviceScreen::Session);
    let accepted = ui.authentication_feedback(1020).unwrap();
    assert_eq!(accepted.status, AuthenticationStatus::Accepted);
    assert_eq!(
        accepted.collapse, before,
        "a fast result cannot teleport the gathering points"
    );
    assert_eq!(ui.lock_handoff_alpha(1180), 255);
    assert_eq!(ui.authentication_feedback(1180).unwrap().collapse, 1024);
    let pose = ui.authentication_feedback(1200);
    let alpha = ui.lock_handoff_alpha(1200);
    ui.session_opened(1200);
    assert_eq!(ui.authentication_feedback(1200), pose);
    assert_eq!(ui.lock_handoff_alpha(1200), alpha);
    assert_eq!(ui.lock_handoff_alpha(1420), 0);
    assert!(!ui.lock_handoff_active(1420));
    assert!(!ui.animating(1421));
}

#[test]
fn failure_returns_an_empty_grid_and_obeys_the_supervisors_retry_deadline() {
    let shell = Shell::new();
    let mut ui = challenge(Mode::Maximum);
    submit(&mut ui, &shell, &[0, 2, 5, 3], 1000);
    ui.take_system_secrets();
    let pose = ui.authentication_feedback(1300).unwrap().collapse;
    let mut rejected = projection(BootPhase::Locked, Mode::Maximum);
    rejected.retry_after_seconds = 3;
    ui.system_projection(rejected, 1300);
    assert_eq!(ui.device_screen(), DeviceScreen::Challenge);
    assert_eq!(ui.authentication_feedback(1300).unwrap().collapse, pose);
    assert_eq!(
        ui.authentication_feedback(1300).unwrap().status,
        AuthenticationStatus::Rejected
    );
    ui.system_projection(rejected, 1400);
    assert_eq!(ui.authentication_retry_seconds(4300), 0);
    assert_eq!(submit(&mut ui, &shell, &[0, 2, 5, 3], 1700), None);
    assert!(ui.take_system_secrets().0.as_bytes().is_empty());
    assert_eq!(ui.authentication_feedback(1700).unwrap().collapse, 0);
    assert_eq!(
        submit(&mut ui, &shell, &[0, 2, 5, 3], 4500),
        Some(Effect::Unlock)
    );
    assert_eq!(ui.device_screen(), DeviceScreen::Opening);
}

#[test]
fn retry_caption_updates_at_its_exact_deadlines_then_returns_to_the_clock_cadence() {
    let shell = Shell::new();
    let mut ui = challenge(Mode::Maximum);
    submit(&mut ui, &shell, &[0, 2, 5, 3], 1000);
    ui.take_system_secrets();
    let mut rejected = projection(BootPhase::Locked, Mode::Maximum);
    rejected.retry_after_seconds = 3;
    ui.system_projection(rejected, 1300);
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 2000);
    assert!(!ui.needs_frame(2299));
    assert!(
        ui.needs_frame(2300),
        "the retry caption is not aligned to the wall clock second"
    );
    renderer.render(&mut pixels, &mut ui, &shell, 2300);
    assert!(!ui.needs_frame(2301));
    renderer.render(&mut pixels, &mut ui, &shell, 4000);
    assert!(
        ui.needs_frame(4300),
        "expiry must remove the countdown without another touch"
    );
    renderer.render(&mut pixels, &mut ui, &shell, 4300);
    assert_eq!(ui.authentication_retry_seconds(4300), 0);
    assert!(!ui.needs_frame(4301));
    assert!(
        ui.needs_frame(5000),
        "the lock clock still updates once a second"
    );
}

#[test]
fn short_patterns_and_queue_failure_have_feedback_without_exposing_or_resubmitting_secrets() {
    let shell = Shell::new();
    let mut ui = challenge(Mode::Maximum);
    assert_eq!(submit(&mut ui, &shell, &[0, 1], 1000), None);
    assert_eq!(
        ui.authentication_feedback(1000).unwrap().status,
        AuthenticationStatus::Rejected
    );
    assert!(ui.take_system_secrets().0.as_bytes().is_empty());
    assert_eq!(
        submit(&mut ui, &shell, &[0, 2, 5, 3], 1500),
        Some(Effect::Unlock)
    );
    ui.system_failed(1520);
    assert_eq!(ui.device_screen(), DeviceScreen::Challenge);
    assert_eq!(
        ui.authentication_feedback(1520).unwrap().status,
        AuthenticationStatus::Rejected
    );
    assert!(ui.take_system_secrets().0.as_bytes().is_empty());
    assert_eq!(ui.key(KeyCode::Escape, 1540), Some(Effect::Lock(true)));
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    assert_eq!(ui.authentication_feedback(1540), None);
}

#[test]
fn installation_recovery_and_storage_faults_retire_the_pattern_loader() {
    let shell = Shell::new();
    for phase in [
        BootPhase::Resume,
        BootPhase::StorageError,
        BootPhase::EntropyError,
    ] {
        let mut ui = challenge(Mode::Maximum);
        submit(&mut ui, &shell, &[0, 2, 5, 3], 1000);
        ui.take_system_secrets();
        ui.system_projection(projection(phase, Mode::Maximum), 1100);
        assert!(ui.authentication_feedback(1100).is_none());
        assert!(ui.session_covered());
        assert_ne!(ui.device_screen(), DeviceScreen::Session);
        assert!(
            !ui.animating(2000),
            "no credential spinner beneath the new system owner"
        );
    }
}

#[test]
fn sleeping_cancels_every_phase_and_low_never_turns_waiting_into_a_decorative_loop() {
    let shell = Shell::new();
    for result in [None, Some(false), Some(true)] {
        let mut ui = challenge(Mode::Maximum);
        submit(&mut ui, &shell, &[0, 2, 5, 3], 1000);
        if let Some(ok) = result {
            ui.take_system_secrets();
            if ok {
                ui.session_opened(1100);
            } else {
                ui.lock_prompt(1100);
            }
        }
        assert_eq!(
            ui.system_button(SystemButton::Power, 1120),
            Some(Effect::Lock(true))
        );
        assert_eq!(ui.device_screen(), DeviceScreen::Off);
        assert!(ui.authentication_feedback(1120).is_none());
        assert!(!ui.animating(5000));
        assert!(ui.take_system_secrets().0.as_bytes().is_empty());
    }
    let mut ui = challenge(Mode::Low);
    submit(&mut ui, &shell, &[0, 2, 5, 3], 1000);
    assert_eq!(ui.authentication_feedback(1000).unwrap().collapse, 1024);
    assert!(ui.session_covered());
    assert!(!ui.animating(1400));
    ui.take_system_secrets();
    ui.session_opened(1400);
    assert_eq!(ui.device_screen(), DeviceScreen::Session);
    assert!(!ui.lock_handoff_active(1400));
}

#[test]
fn anonymous_loader_pixels_do_not_encode_the_submitted_path_or_its_length() {
    let shell = Shell::new();
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    let mut first = challenge(Mode::Maximum);
    let mut second = challenge(Mode::Maximum);
    submit(&mut first, &shell, &[0, 2, 5, 3], 1000);
    submit(&mut second, &shell, &[6, 8, 5, 3, 0, 2], 1000);
    assert_eq!(first.take_system_secrets().0.as_bytes().len(), 6);
    assert_eq!(second.take_system_secrets().0.as_bytes().len(), 9);
    for now in [1000, 1060, 1130, 1260, 1400] {
        renderer.render(&mut pixels, &mut first, &shell, now);
        let reference = pixels.clone();
        renderer.render(&mut pixels, &mut second, &shell, now);
        assert_eq!(pixels, reference);
    }
}

#[test]
fn feedback_cpu_gpu_allocate_nothing_and_retire_the_final_frame_in_all_profiles() {
    let shell = Shell::new();
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut peak = 0;
    for mode in Mode::ALL {
        for accepted in [false, true] {
            let mut ui = challenge(mode);
            let mut cpu = Renderer::new(&mut memory).unwrap();
            let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
            let (_, cost) = allocations::measure(|| {
                submit(&mut ui, &shell, &[0, 2, 5, 3], 1000);
                ui.take_system_secrets();
                let mut backdrop_work = None;
                for now in [1000, 1040, 1120, 1260, 1400, 1800] {
                    cpu.render(&mut pixels, &mut ui, &shell, now);
                    let mut frame = SceneFrame::new(&mut commands, now);
                    gpu.render(&mut frame, &mut ui, &shell, now, 4);
                    peak = peak.max(frame.commands().unwrap().len());
                    let work = (cpu.stats().backdrop_blurs, gpu.blurs);
                    if let Some(initial) = backdrop_work {
                        assert_eq!(
                            work, initial,
                            "the credential loader reuses the prepared public frost"
                        );
                    } else {
                        backdrop_work = Some(work);
                    }
                }
                if accepted {
                    ui.session_opened(1900);
                } else {
                    ui.lock_prompt(1900);
                }
                for now in [1900, 1940, 2020, 2060, 2140, 2219, 2220, 2299, 2300] {
                    cpu.render(&mut pixels, &mut ui, &shell, now);
                    let mut frame = SceneFrame::new(&mut commands, now);
                    gpu.render(&mut frame, &mut ui, &shell, now, 4);
                    peak = peak.max(frame.commands().unwrap().len());
                }
            });
            assert_eq!(cost, allocations::Counts::default());
            assert!(!ui.animating(2301));
            assert!(!ui.needs_frame(2301));
            let endpoint = pixels.clone();
            cpu.invalidate_scene_cache();
            cpu.render(&mut pixels, &mut ui, &shell, 2300);
            assert_eq!(
                pixels, endpoint,
                "retained feedback must match a fresh reconstruction"
            );
        }
    }
    eprintln!("authentication feedback GPU peak={peak}/{MAX_COMMANDS}");
}
