#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;

use gen_desktop::Handedness;
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_hal::{KeyCode, SystemButton};
use gen_shell::Shell;
use gen_system::{
    credential::Method,
    graphics::Mode,
    setup::{BootPhase, Projection, Settings},
};
use gen_ui::{Action, DeviceScreen, Effect, Phase, Renderer, UiState};

fn locked(method: Method, hand: Handedness) -> UiState {
    let mut ui = UiState::new();
    ui.activate(Action::Handedness(hand), 0);
    ui.system_projection(
        Projection {
            phase: BootPhase::Locked,
            method,
            settings: Settings::DEFAULT,
            ..Projection::LOADING
        },
        0,
    );
    ui
}
fn enter(ui: &mut UiState, text: &str, now: u64) {
    for c in text.chars() {
        assert_eq!(ui.key(KeyCode::Character(c), now), None);
    }
}
fn tap(ui: &mut UiState, shell: &Shell, r: gen_ui::Rect, now: u64) -> Option<Effect> {
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 1)
}

#[test]
fn unlock_caption_and_recovery_remain_separate_throughout_the_morph() {
    for method in [Method::Pin, Method::Pattern, Method::Passphrase] {
        for progress in 0..=1024 {
            let layout = gen_ui::layout::lock_screen::LockLayout::new(method, progress, 0);
            assert!(layout.caption.y + layout.caption.h <= layout.recover.y);
            assert!(layout.recover.y + layout.recover.h < gen_ui::HEIGHT as i32 - 9);
        }
    }
}

#[test]
fn reversal_uses_current_pose_and_wipes_before_the_first_closing_frame() {
    let shell = Shell::new();
    let mut ui = locked(Method::Passphrase, Handedness::Right);
    ui.key(KeyCode::Enter, 100);
    assert_eq!(ui.lock_progress(100), 0);
    assert_eq!(
        ui.lock_layout(100).surface,
        gen_ui::layout::lock_screen::OPEN
    );
    enter(&mut ui, "private draft", 140);
    let opening = ui.lock_layout(180);
    assert_eq!(ui.key(KeyCode::Escape, 180), Some(Effect::Lock(true)));
    assert_eq!(ui.lock_layout(180), opening);
    let mut bytes = [0; 128];
    assert_eq!(ui.take_secret(&mut bytes), 0);
    assert!(!ui.keyboard().visible());
    let closing = ui.lock_layout(200);
    ui.key(KeyCode::Enter, 200);
    assert_eq!(ui.lock_layout(200), closing);
    assert_eq!(ui.take_secret(&mut bytes), 0);
    assert_eq!(ui.lock_progress(440), 1024);
    let back = ui.lock_layout(450).back;
    assert_eq!(tap(&mut ui, &shell, back, 450), Some(Effect::Lock(true)));
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    assert_eq!(ui.lock_progress(700), 0);
}

#[test]
fn submitted_secrets_are_taken_once_and_ready_unlocked_do_not_restart_handoff() {
    for method in [Method::Passphrase, Method::Pin] {
        let mut ui = locked(method, Handedness::Right);
        ui.key(KeyCode::Enter, 100);
        let value = if method == Method::Pin {
            "12345678"
        } else {
            "a private passphrase"
        };
        enter(&mut ui, value, 400);
        assert_eq!(ui.key(KeyCode::Enter, 410), Some(Effect::Unlock));
        assert_eq!(ui.device_screen(), DeviceScreen::Opening);
        assert_eq!(ui.key(KeyCode::Enter, 411), None);
        assert_eq!(ui.activate(Action::Unlock, 412), None);
        assert!(ui.session_covered());
        let mut secret = [0; 128];
        assert_eq!(ui.take_secret(&mut secret), value.len());
        assert_eq!(&secret[..value.len()], value.as_bytes());
        assert_eq!(ui.take_secret(&mut secret), 0);
        ui.system_projection(
            Projection {
                phase: BootPhase::Ready,
                method,
                settings: Settings::DEFAULT,
                ..Projection::LOADING
            },
            500,
        );
        assert_eq!(ui.device_screen(), DeviceScreen::Session);
        let alpha = ui.lock_handoff_alpha(580);
        let pose = ui.lock_layout(580);
        ui.session_opened(580);
        assert_eq!(ui.lock_handoff_alpha(580), alpha);
        assert_eq!(ui.lock_layout(580), pose);
        assert_eq!(
            ui.activate(Action::Launch(gen_app_contract::AppId::Notes), 580),
            None
        );
        assert!(!ui.lock_handoff_active(740));
        assert_eq!(ui.lock_handoff_alpha(740), 0);
        ui.session_opened(800);
        assert!(!ui.lock_handoff_active(800));
    }
}

#[test]
fn all_authentication_phases_cancel_restrictively_and_sleep_without_animation() {
    for method in [Method::Passphrase, Method::Pin, Method::Pattern] {
        for at in [120, 360] {
            let mut ui = locked(method, Handedness::Right);
            ui.key(KeyCode::Enter, 100);
            assert_eq!(
                ui.system_button(SystemButton::Power, at),
                Some(Effect::Lock(true))
            );
            assert_eq!(ui.device_screen(), DeviceScreen::Off);
            assert_eq!(ui.lock_progress(at), 0);
            assert!(!ui.animating(at + 1000));
            let mut secret = [0; 128];
            assert_eq!(ui.take_secret(&mut secret), 0);
            assert_eq!(ui.system_button(SystemButton::Power, at + 2000), None);
            assert_eq!(ui.device_screen(), DeviceScreen::Locked);
        }
    }
    let mut ui = locked(Method::Pin, Handedness::Right);
    ui.key(KeyCode::Enter, 100);
    enter(&mut ui, "12345678", 400);
    ui.key(KeyCode::Enter, 410);
    assert_eq!(ui.key(KeyCode::Escape, 420), Some(Effect::Lock(true)));
    let mut secret = [0; 128];
    assert_eq!(ui.take_secret(&mut secret), 0);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
}

#[test]
fn handedness_moves_actions_but_preserves_pin_and_pattern_values() {
    let shell = Shell::new();
    for hand in [Handedness::Right, Handedness::Left] {
        let mut pin = locked(Method::Pin, hand);
        pin.key(KeyCode::Enter, 100);
        let l = pin.lock_layout(400);
        let expected = hand.x(gen_ui::layout::setup::BACK.x, 48, gen_ui::WIDTH as i32);
        assert_eq!(l.back.x, expected);
        for (i, key) in [0, 1, 2, 3, 4, 5, 6, 7].into_iter().enumerate() {
            let mut r = gen_ui::layout::setup::pin(key);
            r.y += l.tool_offset_y;
            assert_eq!(tap(&mut pin, &shell, r, 410 + i as u64 * 2), None);
        }
        assert_eq!(tap(&mut pin, &shell, l.submit, 500), Some(Effect::Unlock));
        let mut secret = [0; 128];
        assert_eq!(pin.take_secret(&mut secret), 8);
        assert_eq!(&secret[..8], b"12345678");

        let mut pattern = locked(Method::Pattern, hand);
        pattern.key(KeyCode::Enter, 100);
        let offset = pattern.lock_layout(400).tool_offset_y;
        let (x, y) = gen_ui::layout::setup::pattern_node(0);
        pattern.pointer(x, y + offset, Phase::Down, &shell, 400);
        for (i, node) in [2, 5, 3].into_iter().enumerate() {
            let (x, y) = gen_ui::layout::setup::pattern_node(node);
            pattern.pointer(x, y + offset, Phase::Move, &shell, 420 + i as u64 * 20);
        }
        let (x, y) = gen_ui::layout::setup::pattern_node(3);
        assert_eq!(
            pattern.pointer(x, y + offset, Phase::Up, &shell, 500),
            Some(Effect::Unlock)
        );
        assert_eq!(pattern.take_secret(&mut secret), 6);
        assert_eq!(&secret[..6], &[0, 1, 2, 5, 4, 3]);
    }
}

#[test]
fn reduced_motion_and_low_keep_destinations_and_do_not_change_authentication() {
    for (reduced_motion, graphics) in [(true, Mode::Maximum), (false, Mode::Low)] {
        let mut ui = UiState::new();
        ui.system_projection(
            Projection {
                phase: BootPhase::Locked,
                method: Method::Pin,
                settings: Settings {
                    reduced_motion,
                    graphics,
                    ..Settings::DEFAULT
                },
                ..Projection::LOADING
            },
            0,
        );
        ui.key(KeyCode::Enter, 100);
        assert_eq!(ui.lock_progress(100), 1024);
        enter(&mut ui, "12345678", 100);
        assert_eq!(ui.key(KeyCode::Enter, 101), Some(Effect::Unlock));
        assert!(ui.session_covered());
        ui.session_opened(102);
        assert_eq!(ui.device_screen(), DeviceScreen::Session);
        assert!(!ui.lock_handoff_active(102));
        assert_eq!(ui.lock_progress(102), 0);
    }
}

#[test]
fn empty_closing_pixels_do_not_depend_on_the_cleared_secret_and_endpoint_is_exact() {
    let shell = Shell::new();
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS + 1];
    pixels[gen_ui::PIXELS] = 0x12345678;
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut first = locked(Method::Passphrase, Handedness::Right);
    renderer.render(&mut pixels, &mut first, &shell, 0);
    let endpoint = pixels.clone();
    first.key(KeyCode::Enter, 100);
    enter(&mut first, "private passphrase", 140);
    first.key(KeyCode::Escape, 180);
    renderer.render(&mut pixels, &mut first, &shell, 180);
    let closed_secret = pixels.clone();
    let mut empty = locked(Method::Passphrase, Handedness::Right);
    empty.key(KeyCode::Enter, 100);
    empty.key(KeyCode::Escape, 180);
    renderer.render(&mut pixels, &mut empty, &shell, 180);
    assert_eq!(pixels, closed_secret);
    renderer.render(&mut pixels, &mut first, &shell, 500);
    assert_eq!(pixels, endpoint);
    assert!(!first.needs_frame_at_interval(501, 8));
    assert!(!first.animating(501));
}

#[test]
fn morph_frames_allocate_nothing_keep_gpu_bounds_and_submit_the_last_frame() {
    let shell = Shell::new();
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut peak = 0;
    for method in [Method::Passphrase, Method::Pin, Method::Pattern] {
        let mut ui = locked(method, Handedness::Right);
        let (_, cost) = allocations::measure(|| {
            ui.key(KeyCode::Enter, 100);
            for now in [100, 140, 180, 220, 300, 339, 340] {
                renderer.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut arena, 1);
                gpu.render(&mut frame, &mut ui, &shell, now, 4);
                peak = peak.max(frame.commands().unwrap().len());
                gen_ui::gpu_scene::SceneRenderer::submitted(&mut ui, now);
            }
            ui.key(KeyCode::Escape, 400);
            renderer.render(&mut pixels, &mut ui, &shell, 639);
            assert!(ui.needs_frame_at_interval(640, 8));
            renderer.render(&mut pixels, &mut ui, &shell, 640);
            assert!(!ui.needs_frame_at_interval(641, 8));
        });
        assert_eq!(cost.allocations, 0);
        assert_eq!(cost.reallocations, 0);
    }
    assert!(peak <= MAX_COMMANDS);
    eprintln!(
        "lock morph GPU peak: {peak}/{MAX_COMMANDS}; logical height {}",
        gen_ui::HEIGHT
    );
}

#[test]
fn successful_handoff_reaches_home_exactly_and_has_no_lingering_frame_deadline() {
    let shell = Shell::new();
    let mut ui = locked(Method::Pin, Handedness::Right);
    ui.key(KeyCode::Enter, 100);
    enter(&mut ui, "12345678", 400);
    ui.key(KeyCode::Enter, 410);
    let mut secret = [0; 128];
    ui.take_secret(&mut secret);
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 499);
    ui.session_opened(500);
    let (_, cost) = allocations::measure(|| {
        for now in [500, 540, 580, 620, 700, 739] {
            renderer.render(&mut pixels, &mut ui, &shell, now);
        }
        assert!(ui.needs_frame_at_interval(740, 8));
        renderer.render(&mut pixels, &mut ui, &shell, 740);
    });
    assert_eq!(cost.allocations, 0);
    assert_eq!(cost.reallocations, 0);
    assert!(!ui.lock_handoff_active(740));
    assert!(!ui.needs_frame_at_interval(741, 8));
    let endpoint = pixels.clone();
    renderer.invalidate_scene_cache();
    renderer.render(&mut pixels, &mut ui, &shell, 740);
    assert_eq!(
        pixels, endpoint,
        "handoff must retire every public outgoing pixel"
    );
    assert_eq!(
        ui.system_button(SystemButton::Power, 750),
        Some(Effect::Lock(true))
    );
    renderer.render(&mut pixels, &mut ui, &shell, 750);
    assert!(pixels.iter().all(|p| *p == 0));
    assert!(!ui.needs_frame_at_interval(60_000, 8));
}
