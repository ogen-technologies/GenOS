use gen_app_contract::AppId;
use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
use gen_hal::KeyCode;
use gen_policy::Resource;
use gen_shell::Shell;
use gen_ui::{
    Action, CACHE_PIXELS, Modal, PIXELS, Phase, PrivacyPage, Renderer, Screen, UiState,
    gpu_scene::SceneRenderer,
    layout,
    navigation::{Animation, Direction, Spec, Style},
};

fn setup() -> (Shell, UiState) {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Privacy, 0);
    (shell, ui)
}
fn frame(renderer: &mut SceneRenderer, ui: &mut UiState, shell: &Shell, now: u64) -> Vec<Command> {
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut scene = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut scene, ui, shell, now, 4);
    let commands = scene
        .commands()
        .expect("bounded two-page composition")
        .to_vec();
    SceneRenderer::submitted(ui, now);
    commands
}
fn route_builds(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|c| {
            matches!(
                c,
                Command::Begin {
                    target: ImageId(9 | 10),
                    ..
                }
            )
        })
        .count()
}

#[test]
fn slide_is_directional_disjoint_and_keeps_chrome_outside_its_layers() {
    for direction in [Direction::Forward, Direction::Back] {
        for p in 0..=1024 {
            let style = Style::new(Animation::Slide, direction, p);
            assert_eq!(style.from.clip.w + style.to.clip.w, gen_ui::WIDTH as i32);
            assert_eq!(style.from.clip.intersection(style.to.clip).w, 0);
            for layer in [style.from, style.to] {
                assert_eq!(layer.clip.y, layout::HEADER_HEIGHT);
                assert_eq!(layer.alpha, 255);
                assert!(layer.clip.x >= 0 && layer.clip.x + layer.clip.w <= gen_ui::WIDTH as i32);
            }
        }
    }
    let start = Style::new(Animation::Slide, Direction::Forward, 0);
    assert_eq!(start.from.x, 0);
    assert_eq!(start.to.x, gen_ui::WIDTH as i32);
    let end = Style::new(Animation::Slide, Direction::Forward, 1024);
    assert_eq!(end.to.x, 0);
    assert_eq!(end.from.clip.w, 0);
    assert_eq!(Spec::new(Animation::Slide, 0).duration_ms(), 120);
    assert_eq!(Spec::new(Animation::Fade, u16::MAX).duration_ms(), 600);
}

#[test]
fn handed_styles_reflect_translation_clips_and_shadow_without_reversing_content() {
    use gen_desktop::Handedness;
    for animation in Animation::ALL {
        for direction in [Direction::Forward, Direction::Back] {
            for progress in 0..=1024 {
                let right = Style::new(animation, direction, progress);
                assert_eq!(right.with_handedness(Handedness::Right), right);
                let left = right.with_handedness(Handedness::Left);
                for (r, l) in [(right.from, left.from), (right.to, left.to)] {
                    assert_eq!(l.x, -r.x);
                    assert_eq!(l.clip.x, gen_ui::WIDTH as i32 - r.clip.x - r.clip.w);
                    assert_eq!(
                        (l.clip.y, l.clip.w, l.clip.h, l.alpha),
                        (r.clip.y, r.clip.w, r.clip.h, r.alpha)
                    );
                }
                assert_eq!(left.edge, right.edge.map(|x| gen_ui::WIDTH as i32 - x));
                if animation == Animation::Slide {
                    assert_eq!(left.from.clip.intersection(left.to.clip).w, 0);
                    assert_eq!(left.from.clip.w + left.to.clip.w, gen_ui::WIDTH as i32);
                }
            }
        }
    }
}

#[test]
fn privacy_push_back_and_rapid_reversal_preserve_visual_position_and_input_safety() {
    let (shell, mut ui) = setup();
    let audit = shell.policy().audit().len();
    ui.activate(Action::InspectApp(AppId::Atlas), 1000);
    let start = ui.navigation_style(1000).unwrap();
    assert_eq!(start.to.x, gen_ui::WIDTH as i32);
    let midway = ui.navigation_style(1070).unwrap();
    assert!(midway.to.x > 0 && midway.to.x < start.to.x);
    ui.key(KeyCode::Escape, 1070);
    assert_eq!(ui.privacy_page(), PrivacyPage::Applications);
    assert_eq!(
        ui.navigation_style(1070),
        Some(midway),
        "return reverses from the visible position"
    );
    assert!(ui.navigation_style(1090).unwrap().to.x > midway.to.x);
    assert!(ui.navigation_style(1500).is_none());

    ui.activate(Action::InspectApp(AppId::Atlas), 2000);
    ui.activate(
        Action::InspectPermission(AppId::Atlas, Resource::Microphone),
        2400,
    );
    assert_eq!(ui.key(KeyCode::One, 2450), None);
    ui.pointer(180, 498, Phase::Down, &shell, 2460);
    assert_eq!(ui.pointer(180, 498, Phase::Up, &shell, 2470), None);
    assert!(ui.key(KeyCode::One, 2700).is_some());
    ui.close(2800);
    let back = ui.navigation_style(2800).unwrap();
    assert_eq!(back.from.x, 0);
    assert!(back.to.x < 0);
    assert_eq!(
        shell.policy().audit().len(),
        audit,
        "navigation never applies an access rule"
    );
}

#[test]
fn configurable_transitions_persist_and_reduced_motion_always_wins() {
    let (_, mut ui) = setup();
    let revision = ui.preferences_revision();
    ui.activate(Action::NavigationAnimation(Animation::Fade), 400);
    assert_ne!(ui.preferences_revision(), revision);
    ui.activate(Action::InspectApp(AppId::Camera), 500);
    let fade = ui.navigation_style(580).unwrap();
    assert_eq!((fade.from.x, fade.to.x), (0, 0));
    assert!(fade.to.alpha > 0 && fade.to.alpha < 255);
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let n = ui.encode_preferences(&mut bytes);
    let mut restored = UiState::new();
    restored.restore_preferences(&bytes[..n]).unwrap();
    assert_eq!(restored.navigation_spec().animation, Animation::Fade);
    ui.activate(Action::ReducedMotion, 590);
    assert!(ui.navigation_style(590).is_none());
    ui.close(700);
    assert_eq!(ui.privacy_page(), PrivacyPage::Applications);
    assert!(ui.navigation_style(700).is_none());
    ui.activate(Action::ReducedMotion, 800);
    ui.activate(Action::NavigationAnimation(Animation::None), 810);
    ui.activate(Action::InspectApp(AppId::Camera), 900);
    assert!(ui.navigation_style(900).is_none());
    assert!(!ui.animating(900));
    ui.navigate_with_transition(Screen::Activity, Spec::new(Animation::Slide, 500), 1200);
    assert!(ui.navigation_style(1550).is_some());
    assert!(ui.navigation_style(1700).is_none());
    ui.activate(Action::NavigationAnimation(Animation::Slide), 1800);
    ui.navigate_with_transition(Screen::Privacy, Spec::new(Animation::Fade, 500), 2000);
    let before = ui.navigation_style(2100).unwrap();
    ui.close(2100);
    assert_eq!(
        ui.navigation_style(2100),
        Some(before),
        "an interrupted custom transition keeps its own composition"
    );
}

#[test]
fn gpu_reuses_existing_layers_without_blur_and_erases_them_after_interruption() {
    let (shell, mut ui) = setup();
    let mut renderer = SceneRenderer::default();
    frame(&mut renderer, &mut ui, &shell, 500);
    ui.activate(Action::InspectApp(AppId::Notes), 1100);
    let first = frame(&mut renderer, &mut ui, &shell, 1101);
    assert_eq!(route_builds(&first), 2);
    assert!(!first.iter().any(|c| matches!(c, Command::Blur { .. })));
    let next = frame(&mut renderer, &mut ui, &shell, 1130);
    assert_eq!(route_builds(&next), 0);
    assert_eq!(
        next.iter()
            .filter(|c| matches!(c, Command::Draw(d) if matches!(d.image, ImageId(9 | 10))))
            .count(),
        2
    );
    assert!(!next.iter().any(|c| matches!(c, Command::Draw(d) if d.primitive == gen_graphics::Primitive::Glyph && d.bounds.y >= layout::HEADER_HEIGHT)), "page text stays cached during the slide");
    assert!(
        next.iter()
            .any(|c| matches!(c, Command::Draw(d) if d.image == ImageId(10) && d.bounds.x > 0))
    );
    ui.system_changed();
    assert_eq!(
        route_builds(&frame(&mut renderer, &mut ui, &shell, 1150)),
        2
    );
    // Invalidation must not forget that these surfaces contain route pixels.
    renderer.invalidate();
    ui.clear_private_view(1160);
    ui.open(Modal::Unlock, 1160);
    let locked = frame(&mut renderer, &mut ui, &shell, 1170);
    for target in [ImageId(9), ImageId(10)] {
        assert!(locked.contains(&Command::Begin { target, clear: 0 }));
        assert!(
            !locked
                .iter()
                .any(|c| matches!(c, Command::Draw(d) if d.image == target))
        );
    }
}

#[test]
fn cpu_endpoints_are_pixel_continuous_and_completion_requests_a_last_frame() {
    let (shell, mut ui) = setup();
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 1500);
    let before = pixels.clone();
    let blurs = renderer.stats().backdrop_blurs;
    ui.activate(Action::InspectApp(AppId::Atlas), 1600);
    renderer.render(&mut pixels, &mut ui, &shell, 1600);
    assert_eq!(
        pixels, before,
        "the first frame retains the outgoing view exactly"
    );
    renderer.render(&mut pixels, &mut ui, &shell, 1680);
    assert_eq!(
        &pixels[..gen_ui::WIDTH * layout::HEADER_HEIGHT as usize],
        &before[..gen_ui::WIDTH * layout::HEADER_HEIGHT as usize]
    );
    assert!(ui.needs_frame(1880));
    renderer.render(&mut pixels, &mut ui, &shell, 1880);
    let settled = pixels.clone();
    renderer.render(&mut pixels, &mut ui, &shell, 1881);
    assert_eq!(pixels, settled);
    assert!(!ui.needs_frame(1882));
    assert_eq!(renderer.stats().backdrop_blurs, blurs);
}

#[test]
fn settings_choice_uses_the_same_geometry_as_the_native_touch_target() {
    let (shell, mut ui) = setup();
    ui.open(Modal::Preferences, 1000);
    for (i, choice) in Animation::ALL.into_iter().enumerate() {
        let r = layout::navigation_choice(i);
        let at = 1400 + i as u64 * 100;
        ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Down, &shell, at);
        assert_eq!(
            ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Up, &shell, at + 10),
            None
        );
        assert_eq!(ui.navigation_spec().animation, choice);
    }
}
