#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    AppId,
    scene::{AppScene, Navigation, NavigationChange as N},
};
use gen_shell::Shell;
use gen_ui::{Action, CACHE_PIXELS, Modal, PIXELS, Phase, Renderer, UiState};
#[test]
fn retained_parent_cost_is_bounded_and_tracking_and_rendering_do_not_allocate() {
    let mut shell = Shell::new();
    shell
        .trusted_applications_mut()
        .trusted_policy_mut()
        .set_locked(false, 0)
        .unwrap();
    shell
        .trusted_applications_mut()
        .launch(AppId::Contacts, 0)
        .unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.open(Modal::Application(AppId::Contacts), 0);
    let mut scene = AppScene {
        navigation: Navigation {
            route: 1,
            parent: 0,
            change: N::Reset,
        },
        ..Default::default()
    };
    scene.nodes = core::array::from_fn(|i| {
        Some(gen_app_contract::scene::Node {
            id: i as u16 + 1,
            kind: gen_app_contract::scene::NodeKind::Label,
            x: 24,
            y: i as u16 * 18,
            width: 432,
            height: 18,
            text: gen_app_contract::Text::new(&"M".repeat(96)).unwrap(),
            value: 0,
        })
    });
    scene.validate().unwrap();
    ui.show_application(AppId::Contacts, scene, 500);
    let (_, cost) = allocations::measure(|| {
        for route in 2..=13 {
            scene.chrome.can_go_back = true;
            scene.navigation = Navigation {
                route,
                parent: route - 1,
                change: N::Push,
            };
            ui.show_application(AppId::Contacts, scene, u64::from(route) * 500);
        }
    });
    // 12 retained parents + one replaceable current scene per update. The
    // transition references the retained parent; it never duplicates its data.
    assert!(
        cost.requested_bytes <= 24 * (core::mem::size_of::<AppScene>() + 32),
        "{cost:?}"
    );
    let mut scratch = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut scratch).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 6800);
    let blurs = renderer.stats().backdrop_blurs;
    for (index, hand) in gen_desktop::Handedness::ALL.into_iter().enumerate() {
        let start = 7000 + index as u64 * 1000;
        ui.activate(Action::Handedness(hand), start - 200);
        renderer.render(&mut pixels, &mut ui, &shell, start - 100);
        let point = |x| hand.x(x, 0, gen_ui::WIDTH as i32);
        let (_, cost) = allocations::measure(|| {
            ui.pointer(point(8), 360, Phase::Down, &shell, start);
            for i in 1..=8 {
                ui.pointer(
                    point(8 + i * 20),
                    360,
                    Phase::Move,
                    &shell,
                    start + i as u64 * 16,
                );
                renderer.render(&mut pixels, &mut ui, &shell, start + i as u64 * 16);
                assert!(
                    hand.direction(
                        ui.native_navigation_style(start + i as u64 * 16)
                            .unwrap()
                            .from
                            .x
                    ) > 0
                );
            }
            ui.pointer(point(168), 360, Phase::Cancel, &shell, start + 140);
            renderer.render(&mut pixels, &mut ui, &shell, start + 160);
        });
        assert_eq!(cost, allocations::Counts::default());
    }
    assert_eq!(renderer.stats().backdrop_blurs, blurs);
    eprintln!(
        "native parent scene: {} bytes; 12 parents x 4 residents <= {} bytes (+ Arc metadata); tracking+CPU drawing: 0 allocations",
        core::mem::size_of::<AppScene>(),
        core::mem::size_of::<AppScene>() * 48
    );
}
