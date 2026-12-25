use gen_desktop::catalog::AppId;
use gen_policy::{Mode, Resource};
use gen_shell::Shell;
use gen_ui::{
    Action, CACHE_PIXELS, Effect, Modal, PIXELS, Phase, Renderer, Screen, UiState, effects,
};

#[test]
fn backdrop_filter_spreads_edges_and_preserves_uniform_color() {
    let mut source = vec![0x123456; PIXELS];
    let mut out = vec![0; PIXELS];
    let mut small = vec![0; effects::SMALL_PIXELS];
    let mut scratch = small.clone();
    effects::blur(&source, &mut out, &mut small, &mut scratch);
    assert!(out.iter().all(|p| *p == 0x123456));
    source.fill(0);
    for y in 390..410 {
        for x in 230..250 {
            source[y * 480 + x] = 0xffffff;
        }
    }
    effects::blur(&source, &mut out, &mut small, &mut scratch);
    assert_ne!(
        out[400 * 480 + 220],
        0,
        "blur must spread beyond the original shape"
    );
    assert!(
        out[400 * 480 + 240] < 0xffffff,
        "center must be filtered too"
    );
}
#[test]
fn modal_blur_is_cached_and_invalidated_by_security_changes() {
    let mut shell = Shell::new();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.open(Modal::Preferences, 1000);
    renderer.render(&mut pixels, &mut ui, &shell, 1016);
    assert_eq!(renderer.stats().backdrop_blurs, 2);
    renderer.render(&mut pixels, &mut ui, &shell, 1032);
    assert_eq!(renderer.stats().backdrop_blurs, 2);
    shell.execute("unlock", 1, &mut String::new()).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 1048);
    assert_eq!(renderer.stats().backdrop_blurs, 3);
    ui.activate(Action::Contrast, 1100);
    renderer.render(&mut pixels, &mut ui, &shell, 1116);
    assert_eq!(renderer.stats().backdrop_blurs, 3);
}
fn tap(ui: &mut UiState, shell: &Shell, x: i32, y: i32, now: u64) -> Option<Effect> {
    assert_eq!(ui.pointer(x, y, Phase::Down, shell, now), None);
    ui.pointer(x, y, Phase::Up, shell, now + 1)
}
#[test]
fn pointer_requires_matching_press_and_release_and_fresh_state() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(
        Action::InspectPermission(AppId::Atlas, Resource::LocationPrecise),
        0,
    );
    assert_eq!(ui.pointer(188, 426, Phase::Up, &shell, 300), None);
    ui.pointer(188, 426, Phase::Down, &shell, 300);
    ui.pointer(148, 426, Phase::Move, &shell, 301);
    assert_eq!(ui.pointer(188, 426, Phase::Up, &shell, 302), None);
    ui.pointer(188, 426, Phase::Down, &shell, 310);
    ui.invalidate();
    assert_eq!(ui.pointer(188, 426, Phase::Up, &shell, 311), None);
    assert_eq!(
        tap(&mut ui, &shell, 188, 426, 320),
        Some(Effect::AppRule {
            id: AppId::Atlas,
            resource: Resource::LocationPrecise,
            mode: Mode::Once,
            seconds: 60
        })
    );
    assert!(shell.policy().locked());
}
#[test]
fn modal_blocks_underlying_navigation_and_ignores_moving_targets() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(Modal::Preferences, 1000);
    assert_eq!(tap(&mut ui, &shell, 188, 444, 1100), None);
    assert_eq!(tap(&mut ui, &shell, 240, 744, 1300), None);
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(tap(&mut ui, &shell, -1, 100, 1400), None);
}
#[test]
fn motion_settles_and_preferences_do_not_change_authorization() {
    let shell = Shell::new();
    let events = shell.policy().audit().len();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.navigate(Screen::Privacy, 1000);
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    assert!(!ui.needs_frame(1015));
    assert!(ui.needs_frame(1016));
    renderer.render(&mut pixels, &mut ui, &shell, 1300);
    assert!(!ui.needs_frame(1500));
    ui.activate(Action::ReducedMotion, 1500);
    ui.open(Modal::Preferences, 1500);
    assert!(!ui.animating(1501));
    assert_eq!(ui.progress(1501), 1024);
    ui.activate(Action::Contrast, 1502);
    assert_eq!(shell.policy().audit().len(), events);
    ui.close(1503);
    assert_eq!(ui.modal(), None);
}
#[test]
fn animated_close_returns_to_page_and_emergency_intent_is_accessible() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.navigate(Screen::Privacy, 0);
    ui.open(Modal::Preferences, 0);
    renderer.render(&mut pixels, &mut ui, &shell, 300);
    ui.close(400);
    renderer.render(&mut pixels, &mut ui, &shell, 480);
    assert!(ui.modal().is_some());
    renderer.render(&mut pixels, &mut ui, &shell, 700);
    assert_eq!(ui.modal(), None);
    assert_eq!(tap(&mut ui, &shell, 372, 102, 800), Some(Effect::Emergency));
}
