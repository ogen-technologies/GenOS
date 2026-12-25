//! The production private-epoch path, not the public descriptor probe.
extern crate std;
use super::{
    layout::{Configuration, Layout},
    packets::{Pass, Staging},
    *,
};
use gen_boot::Region;
use gen_ui::{Action, Modal, Screen, UiState, gpu_scene::SceneRenderer};
use std::vec;

fn private_layout() -> Layout {
    let (font, (logo, _)) = gen_ui::gpu_assets::for_extent([800, 1280]);
    let layout = Layout::claim_public(
        Region::new(0x48000000, 0x3000000).unwrap(),
        Region::new(0x48200000, 43_708_416).unwrap(),
        [],
        Region::new(0x7f140000, 0xdb0000).unwrap(),
        Configuration {
            logical: [gen_ui::WIDTH as u32, gen_ui::HEIGHT as u32],
            atlas: [font.width, font.height],
            logo,
            demand: Demand {
                passes: device::PASSES,
                draw_batches: MAX_INSTANCES,
                instances: MAX_INSTANCES,
                instance_bytes: MAX_INSTANCES * 128,
                vertex_bytes: MAX_INSTANCES * 576,
            },
            tiler_heap_bytes: 4 * 1024 * 1024,
        },
    )
    .unwrap();
    assert_eq!(layout.owned().size, 43_708_416);
    layout
}

#[test]
fn real_ogen_scenes_encode_with_owned_private_surfaces_and_exact_bsp_budget() {
    let layout = private_layout();
    let (font, _) = gen_ui::gpu_assets::for_extent([800, 1280]);
    let font = font.mapping();
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut packets = vec![0; 1024 * 1024 / 8];
    let mut inputs = vec![0; 1024 * 1024 / 4];
    let mut passes = [Pass::default(); device::PASSES];
    let shell = gen_shell::Shell::new();
    for mode in gen_system::graphics::Mode::ALL {
        let mut ui = UiState::new();
        ui.session_opened(0);
        ui.activate(Action::GraphicsMode(mode), 0);
        let mut renderer = SceneRenderer::default();
        let mut divisor = 4;
        for step in 0..8 {
            let at = 1000 + step * 1000;
            match step {
                0 => ui.navigate(Screen::Home, at),
                1 => ui.navigate(Screen::Widgets, at),
                2 => ui.navigate(Screen::Applications, at),
                3 => ui.open_search(at),
                4 => ui.open(Modal::Controls, at),
                5 => ui.navigate(Screen::Home, at),
                6 => ui.open(Modal::Preferences, at),
                7 => {
                    ui.system_button(gen_hal::SystemButton::Power, at);
                }
                _ => unreachable!(),
            }
            for delta in [0, 80, 400] {
                let epoch = 1 + u64::from(step == 7);
                if step == 7 {
                    renderer.invalidate();
                }
                let bindings = layout.bindings_at(2, epoch).unwrap();
                let mut frame = SceneFrame::new(&mut commands, epoch);
                renderer.render(&mut frame, &mut ui, &shell, at + delta, 4);
                let plan = Plan::validate(
                    &frame,
                    &bindings,
                    &font,
                    epoch,
                    divisor,
                    layout.demand(),
                    Some(epoch),
                )
                .unwrap_or_else(|e| panic!("plan: {mode:?}, step {step}, delta {delta}: {e:?}"));
                layout
                    .arena()
                    .encode(
                        &plan,
                        layout.programs(),
                        Staging {
                            commands: &mut packets,
                            inputs: &mut inputs,
                            passes: &mut passes,
                        },
                    )
                    .unwrap_or_else(|e| {
                        panic!("packets: {mode:?}, step {step}, delta {delta}: {e:?}")
                    });
                divisor = plan.divisor();
            }
        }
    }
}

#[test]
fn real_setup_pattern_and_text_updates_encode_and_cancel_without_stale_draws() {
    use gen_hal::KeyCode;
    use gen_system::{
        credential::Method,
        setup::{BootPhase, Projection, Settings},
    };
    use gen_ui::{Phase, layout::setup as geometry};

    let layout = private_layout();
    let (font, _) = gen_ui::gpu_assets::for_extent([800, 1280]);
    let font = font.mapping();
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut packets = vec![0; 1024 * 1024 / 8];
    let mut inputs = vec![0; 1024 * 1024 / 4];
    let mut passes = [Pass::default(); device::PASSES];
    let shell = gen_shell::Shell::new();
    let bindings = layout.bindings_at(2, 1).unwrap();
    for mode in gen_system::graphics::Mode::ALL {
        for method in [Method::Pattern, Method::Passphrase] {
            let mut ui = UiState::new();
            ui.system_projection(
                Projection {
                    phase: BootPhase::Locked,
                    method,
                    settings: Settings {
                        graphics: mode,
                        ..Settings::DEFAULT
                    },
                    ..Projection::LOADING
                },
                0,
            );
            ui.key(KeyCode::Enter, 100);
            let mut renderer = SceneRenderer::default();
            let mut divisor = 4;
            let mut baseline_lines = 0;
            let mut live_lines = 0;
            for step in 0..=8 {
                let now = 1200 + step * 40;
                if method == Method::Pattern && step > 0 {
                    let (node, phase) = match step {
                        1 => (0, Phase::Down),
                        2 => (1, Phase::Move),
                        3 => (2, Phase::Move),
                        4 => (5, Phase::Move),
                        _ => (5, Phase::Cancel),
                    };
                    let (x, y) = geometry::pattern_node(node);
                    assert_eq!(ui.pointer(x, y, phase, &shell, now), None);
                } else if step > 0 {
                    let key = if step <= 4 {
                        KeyCode::Character('x')
                    } else {
                        KeyCode::Backspace
                    };
                    assert_eq!(ui.key(key, now), None);
                }
                let mut frame = SceneFrame::new(&mut commands, 1);
                renderer.render(&mut frame, &mut ui, &shell, now, 4);
                let draws = frame.commands().unwrap();
                assert!(draws.iter().any(|c| matches!(
                    c,
                    Command::Begin {
                        target: ImageId::OUTPUT,
                        clear: 0
                    }
                )));
                assert!(
                    draws
                        .iter()
                        .any(|c| matches!(c, Command::Draw(d) if d.primitive == Primitive::Glyph))
                );
                let lines = draws
                    .iter()
                    .filter(|c| {
                        matches!(c, Command::Draw(d)
                    if d.primitive == Primitive::Line
                    && d.bounds.intersection(geometry::PATTERN).w > 0
                    && d.bounds.intersection(geometry::PATTERN).h > 0)
                    })
                    .count();
                if step == 0 {
                    baseline_lines = lines;
                }
                if step == 4 {
                    live_lines = lines;
                }
                if method == Method::Pattern && step >= 5 {
                    assert_eq!(
                        lines, baseline_lines,
                        "cancelled trace must disappear from the new frame"
                    );
                }
                let plan = Plan::validate(
                    &frame,
                    &bindings,
                    &font,
                    1,
                    divisor,
                    layout.demand(),
                    Some(1),
                )
                .unwrap();
                let encoded = layout
                    .arena()
                    .encode(
                        &plan,
                        layout.programs(),
                        Staging {
                            commands: &mut packets,
                            inputs: &mut inputs,
                            passes: &mut passes,
                        },
                    )
                    .unwrap();
                assert_eq!(encoded.passes().len(), plan.demand().passes);
                divisor = plan.divisor();
                SceneRenderer::submitted(&mut ui, now);
            }
            if method == Method::Pattern {
                assert!(live_lines > baseline_lines);
            }
            assert!(
                ui.take_system_secrets().0.as_bytes().is_empty(),
                "no synthetic credential is submitted"
            );
        }
    }
}

#[test]
fn vector_atlas_is_private_and_uses_the_existing_native_layer_pipeline() {
    use gen_graphics::{Draw, ImageId, Primitive, Rect, resources::Content};
    let layout = private_layout();
    let (font, _) = gen_ui::gpu_assets::for_extent([800, 1280]);
    let mapping = font.mapping();
    let bindings = layout.bindings_at(0, 7).unwrap();
    let atlas = bindings[ImageId::VECTOR.0 as usize].unwrap();
    assert_eq!(atlas.surface().content, Content::Private { epoch: 7 });
    assert_eq!((atlas.surface().width, atlas.surface().height), (256, 128));
    let mut commands = [Command::EMPTY; 2];
    let mut frame = SceneFrame::new(&mut commands, 7);
    frame.push(Command::Begin {
        target: ImageId::OUTPUT,
        clear: 0xff000000,
    });
    frame.push(Command::Draw(Draw {
        primitive: Primitive::Layer,
        image: ImageId::VECTOR,
        bounds: Rect::new(208, 168, 64, 64),
        source: Rect::new(0, 0, 64, 64),
        alpha: 255,
        ..Draw::default()
    }));
    let plan = Plan::validate(&frame, &bindings, &mapping, 7, 4, layout.demand(), Some(7)).unwrap();
    let mut packets = vec![0; 8192];
    let mut inputs = vec![0; 1024];
    let mut passes = [Pass::default(); 2];
    assert!(
        layout
            .arena()
            .encode(
                &plan,
                layout.programs(),
                Staging {
                    commands: &mut packets,
                    inputs: &mut inputs,
                    passes: &mut passes,
                }
            )
            .is_ok()
    );
    assert!(Plan::validate(&frame, &bindings, &mapping, 8, 4, layout.demand(), Some(8)).is_err());
}
