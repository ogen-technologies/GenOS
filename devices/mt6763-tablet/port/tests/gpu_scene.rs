use gen_boot::Region;
use gen_graphics::{
    instance::Instance,
    resources::{Content, Format, SurfaceDescriptor},
    *,
};
use ogen_t40_port::gpu::{
    arena::{Error as MemoryError, Memory},
    bifrost::GpuRange,
    scene::{
        Binding, Demand, MAX_INSTANCES, Plan, TEXTURES,
        assets::Upload,
        layout::{Configuration, Layout, Use},
        packets::{Pass, Staging, Usage},
    },
};
#[path = "../../../../crates/ui/tests/support/allocations.rs"]
mod allocations;
#[path = "../../core-preview/runtime/native_scene/campaign/pixels/cases.rs"]
mod pixel_cases;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;

fn capacity() -> Demand {
    Demand {
        draw_batches: MAX_INSTANCES,
        passes: MAX_COMMANDS * 3,
        instances: MAX_INSTANCES,
        instance_bytes: MAX_INSTANCES * 128,
        vertex_bytes: MAX_INSTANCES * 576,
    }
}
fn binding(
    index: usize,
    width: u32,
    height: u32,
    format: Format,
    logical: [u32; 2],
    content: Content,
) -> Binding {
    Binding::new(
        GpuRange::new(0x1000000 + index as u64 * 0x400000, 0x400000).unwrap(),
        0,
        SurfaceDescriptor {
            width,
            height,
            stride_bytes: (width as usize * format.bytes()).next_multiple_of(64),
            format,
            content,
        },
        logical,
    )
    .unwrap()
}
fn layout_config() -> (Configuration, GlyphMap) {
    let viewport =
        gen_hal::viewport::Viewport::fit(800, 1280, gen_ui::WIDTH, gen_ui::HEIGHT).unwrap();
    let font = gen_ui::gpu_assets::FontAtlas::for_width(viewport.width, gen_ui::WIDTH);
    let (logo, _) = gen_ui::gpu_assets::logo(viewport.width, gen_ui::WIDTH);
    let config = Configuration {
        logical: [gen_ui::WIDTH as u32, gen_ui::HEIGHT as u32],
        atlas: [font.width, font.height],
        logo,
        demand: Demand {
            passes: 64,
            ..capacity()
        },
        tiler_heap_bytes: 4 * 1024 * 1024,
    };
    (config, font.mapping())
}

fn claimed_layout() -> Layout {
    Layout::claim_public(
        Region::new(0x40080000, 0xc800000).unwrap(),
        Region::new(0x48200000, 48 * 1024 * 1024).unwrap(),
        [
            Region::new(0x40200000, 0x2000000).unwrap(),
            Region::new(0x42200000, 48 * 1024 * 1024).unwrap(),
        ],
        Region::new(0x7f140000, 0xdb0000).unwrap(),
        layout_config().0,
    )
    .unwrap()
}

fn resources() -> ([Option<Binding>; TEXTURES], GlyphMap) {
    (claimed_layout().bindings(0).unwrap(), layout_config().1)
}

#[test]
fn native_layer_sampler_copies_aligned_texels_and_filters_fractional_motion() {
    let layout = claimed_layout();
    let bindings = layout.bindings(0).unwrap();
    let (_, font) = layout_config();
    let mut packets = vec![0; 8192];
    let mut inputs = vec![0; 1024];
    let mut passes = [Pass::default(); 2];
    let mut commands = [Command::EMPTY; 4];
    for (dx, second_dx, nearest) in [(0, 0, true), (20, -5, true), (1, 1, false), (0, 1, false)] {
        let mut frame = SceneFrame::new(&mut commands, 1);
        frame.push(Command::Begin {
            target: ImageId::OUTPUT,
            clear: 0xff102030,
        });
        let mut canvas = gen_ui::Canvas::recording(&mut frame, 480, 800).unwrap();
        canvas.layer_region(
            Rect::new(120 + dx, 200, 120, 200),
            ImageId(9),
            Rect::new(120, 200, 120, 200),
        );
        canvas.layer_region(
            Rect::new(240 + second_dx, 400, 120, 200),
            ImageId(9),
            Rect::new(240, 400, 120, 200),
        );
        let plan = Plan::prepare(&frame, &bindings, &font, 1, 4, capacity()).unwrap();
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
        // Follow the actual vertex -> tiler -> sampler pointers, not a copy
        // of the encoder's offsets. Both draws must remain one ordered batch.
        let base = layout.mapping(Use::Commands).unwrap().virtual_start;
        let word = |address: u64| encoded.commands()[((address - base) / 8) as usize];
        let vertex = u64::from(encoded.passes()[0].geometry_head().unwrap());
        let tiler = word(vertex + 24);
        let sampler = word(tiler + 21 * 8);
        assert_eq!(word(sampler), if nearest { 0x1e299901 } else { 0x06299901 });
        assert_eq!(encoded.passes()[0].draw_batches(), 1);
        assert_eq!(encoded.usage().varyings, 2 * 4 * (16 + 128));
    }
}

#[test]
fn public_mixed_pixels_change_batching_without_changing_the_picture() {
    let layout = claimed_layout();
    let bindings = layout.bindings(0).unwrap();
    let (_, font) = layout_config();
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut grouped = Vec::new();
    let mut points = [[0; 2]; 512];
    pixel_cases::points(&mut points, 20);
    assert!(points.iter().all(|[x, y]| *x < 800 && *y < 1280));
    let mut expected = [0; 512];
    pixel_cases::flat_points(&mut points, &mut expected);
    for n in 0..128 {
        let left = 16.0 + (20 + n % 8 * 56) as f64 * 1.6;
        let top = (40 + n / 8 * 46) as f64 * 1.6;
        for i in 0..4 {
            let [x, y] = points[n * 4 + i].map(f64::from);
            assert!(x < 800.0 && y < 1280.0);
            assert!(y > top && y < top + 38.0 * 1.6);
            assert_eq!(x > left && x < left + 50.0 * 1.6, i < 3);
            assert_eq!(expected[n * 4 + i], if i < 3 { 0xff00ff } else { 0x102030 });
        }
    }
    for changed in [false, true] {
        for interleaved in [false, true] {
            let mut frame = SceneFrame::new(&mut commands, 1);
            frame.push(Command::Begin {
                target: ImageId::OUTPUT,
                clear: 0xff102030,
            });
            pixel_cases::mixed(&mut frame, interleaved, changed);
            let draws: Vec<_> = frame
                .commands()
                .unwrap()
                .iter()
                .filter_map(|c| {
                    if let Command::Draw(draw) = c {
                        Some(*draw)
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(draws.len(), 384);
            let plan = Plan::prepare(&frame, &bindings, &font, 1, 4, capacity()).unwrap();
            assert_eq!(
                plan.demand().draw_batches,
                if interleaved { 256 } else { 2 }
            );
            check_native_input_chain(&layout, &plan);
            if interleaved {
                // Cells are disjoint; each still draws its background before
                // its two glyphs. Reordering independent cells is equivalent.
                for n in 0..128 {
                    assert_eq!(draws[n * 3], grouped[n]);
                    assert_eq!(
                        &draws[n * 3 + 1..n * 3 + 3],
                        &grouped[128 + n * 2..130 + n * 2]
                    );
                }
            } else {
                for (n, tile) in draws[..128].iter().enumerate() {
                    assert_eq!(tile.top, pixel_cases::color(n, changed));
                    for other in &draws[..n] {
                        let overlap = tile.bounds.intersection(other.bounds);
                        assert!(overlap.w == 0 || overlap.h == 0);
                    }
                    for glyph in &draws[128 + n * 2..130 + n * 2] {
                        assert_eq!(glyph.bounds.intersection(tile.bounds), glyph.bounds);
                    }
                }
                grouped = draws;
            }
        }
    }
}

/// Decode the actual GPU links and attribute-buffer addresses, independently
/// of the encoder's placement constants. Every emitted draw must fetch its
/// own compact instances, including transitions between one and many instances.
fn check_native_input_chain(layout: &Layout, plan: &Plan<'_>) {
    let mut packets = vec![0; 1024 * 1024 / 8];
    let mut inputs = vec![0; 1024 * 1024 / 4];
    let mut passes = [Pass::default(); 64];
    let encoded = layout
        .arena()
        .encode(
            plan,
            layout.programs(),
            Staging {
                commands: &mut packets,
                inputs: &mut inputs,
                passes: &mut passes,
            },
        )
        .unwrap();
    let commands_base = layout.mapping(Use::Commands).unwrap().virtual_start;
    let inputs_base = layout.mapping(Use::Inputs).unwrap().virtual_start;
    let word = |address: u64| encoded.commands()[((address - commands_base) / 8) as usize];
    let mut head = u64::from(encoded.passes()[0].geometry_head().unwrap());
    let mut batch = 0;
    for step in plan.steps().unwrap() {
        let gen_graphics::batch::Step::Draw(draws) = step else {
            continue;
        };
        assert_ne!(head, 0);
        let vertex_header = word(head + 16);
        assert_eq!((vertex_header >> 16) & 0xffff, batch * 2 + 1);
        let buffers = word(head + 128);
        let instances = word(buffers + 16) & 0x00ff_ffff_ffff_ffc0;
        let descriptor = word(buffers + 24);
        let stride = descriptor as u32 as usize;
        assert_eq!(stride, if draws.len() == 1 { 0 } else { 88 });
        assert_eq!(descriptor >> 32, (draws.len() * 88) as u64);
        for (i, draw) in draws.draws().enumerate() {
            let offset = (instances - inputs_base) as usize + i * stride;
            assert_eq!(
                &encoded.inputs()[offset / 4..offset / 4 + 22],
                Instance::new(draw, plan.font()).unwrap().words(),
                "batch {batch}, instance {i}"
            );
        }
        let tiler = word(head + 24);
        let tiler_header = word(tiler + 16);
        assert_eq!((tiler_header >> 16) & 0xffff, batch * 2 + 2);
        assert_eq!(tiler_header >> 32, ((batch * 2) << 16) | (batch * 2 + 1));
        head = word(tiler + 24);
        batch += 1;
    }
    assert_eq!(head, 0);
    assert_eq!(batch as usize, plan.demand().draw_batches);
}

#[test]
fn public_gesture_fixture_exercises_retained_content_cold_and_warm() {
    use gen_ui::{UiState, gpu_scene::SceneRenderer};
    let layout = claimed_layout();
    let bindings = layout.bindings(0).unwrap();
    let (_, font) = layout_config();
    let shell = gen_shell::Shell::new();
    let mut ui = UiState::new();
    ui.session_opened(0);
    let mut renderer = SceneRenderer::default();
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut packets = vec![0; 1024 * 1024 / 8];
    let mut inputs = vec![0; 1024 * 1024 / 4];
    let mut passes = [Pass::default(); 64];
    for gesture in 0..4 {
        let at = pixel_cases::gesture(&mut ui, &shell, gesture);
        if gesture < 2 {
            assert_ne!(ui.page_offset(at), 0);
        }
        let mut cold_passes = 0;
        for warm in [false, true] {
            if !warm {
                renderer.invalidate();
            }
            let mut frame = SceneFrame::new(&mut commands, 1);
            renderer.render(&mut frame, &mut ui, &shell, at, 4);
            let plan = Plan::prepare(&frame, &bindings, &font, 1, 4, capacity()).unwrap();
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
                .unwrap();
            if warm {
                assert!(plan.demand().passes < cold_passes);
            } else {
                cold_passes = plan.demand().passes;
            }
        }
    }
}

#[test]
fn actual_ogen_scenes_encode_without_allocation_across_profiles_and_transitions() {
    use gen_ui::{Action, Modal, Screen, UiState, gpu_scene::SceneRenderer};
    let layout = claimed_layout();
    let bindings = layout.bindings(0).unwrap();
    let (_, font) = layout_config();
    let shell = gen_shell::Shell::new();
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let (arena, library) = (layout.arena(), layout.programs());
    let mut inputs = vec![0x0badf00d; 1024 * 1024 / 4];
    let mut packets = vec![0x0badf00d; 1024 * 1024 / 8];
    let mut passes = [Pass::default(); 64];
    let mut maxima = Demand::default();
    let mut packet_max = Usage {
        commands: 0,
        inputs: 0,
        varyings: 0,
        passes: 0,
    };
    for mode in gen_system::graphics::Mode::ALL {
        let mut ui = UiState::new();
        ui.session_opened(0);
        ui.sync_applications(&shell);
        ui.activate(Action::GraphicsMode(mode), 0);
        let mut renderer = SceneRenderer::default();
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
                let mut frame = SceneFrame::new(&mut commands, epoch);
                renderer.render(&mut frame, &mut ui, &shell, at + delta, 4);
                let (result, counts) = allocations::measure(|| {
                    let plan = Plan::prepare(&frame, &bindings, &font, epoch, 4, capacity())?;
                    let encoded = arena.encode(
                        &plan,
                        library,
                        Staging {
                            commands: &mut packets,
                            inputs: &mut inputs,
                            passes: &mut passes,
                        },
                    )?;
                    assert_eq!(encoded.passes().len(), plan.demand().passes);
                    assert_eq!(
                        encoded
                            .passes()
                            .iter()
                            .map(|pass| usize::from(pass.draw_batches()))
                            .sum::<usize>(),
                        plan.demand().draw_batches
                    );
                    Ok::<_, GraphicsError>((plan.demand(), encoded.usage()))
                });
                let (demand, usage) = result.unwrap_or_else(|error| {
                    panic!("{mode:?}, step {step}, delta {delta}: {error:?}")
                });
                assert_eq!(counts, allocations::Counts::default());
                assert_eq!(usage.inputs, demand.instance_bytes + 64);
                assert_eq!(usage.varyings, demand.vertex_bytes);
                assert_eq!(packets.last(), Some(&0x0badf00d));
                assert_eq!(inputs.last(), Some(&0x0badf00d));
                packet_max.commands = packet_max.commands.max(usage.commands);
                packet_max.inputs = packet_max.inputs.max(usage.inputs);
                packet_max.varyings = packet_max.varyings.max(usage.varyings);
                packet_max.passes = packet_max.passes.max(usage.passes);
                maxima.instances = maxima.instances.max(demand.instances);
                maxima.instance_bytes = maxima.instance_bytes.max(demand.instance_bytes);
                maxima.vertex_bytes = maxima.vertex_bytes.max(demand.vertex_bytes);
                maxima.draw_batches = maxima.draw_batches.max(demand.draw_batches);
                maxima.passes = maxima.passes.max(demand.passes);
            }
        }
    }
    eprintln!("public OGEN maxima across 72 frames: {maxima:?}, packets: {packet_max:?}");
    assert!(maxima.instances > 100);
    assert!(core::mem::size_of::<Plan<'_>>() <= 128);
}

#[test]
fn uploads_preserve_color_and_coverage_with_bottom_up_rows_and_zero_padding() {
    let glyphs = GlyphMap(&[(0, 0, 2, 1), (0, 1, 2, 1)]);
    let cases = [
        (
            ImageId::FONT,
            Format::Alpha8,
            ImagePixels::AlphaRuns(&[1, 0, 9, 1, 0, 23, 1, 0, 41, 1, 0, 65]),
            Some(glyphs),
            &[[9, 23, 0, 0], [41, 65, 0, 0]][..],
        ),
        (
            ImageId::FONT,
            Format::Alpha8,
            ImagePixels::Alpha(&[9, 23, 41, 65]),
            Some(glyphs),
            &[[9, 23, 0, 0], [41, 65, 0, 0]][..],
        ),
        (
            ImageId::WALLPAPER,
            Format::Xrgb8,
            ImagePixels::Xrgb(&[0xff010203, 0x80112233, 0x4008090a, 0x12040506]),
            None,
            &[[3, 2, 1, 0], [10, 9, 8, 0]][..],
        ),
        (
            ImageId::LOGO,
            Format::Rgba8,
            ImagePixels::Rgba(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]),
            None,
            &[[1, 2, 3, 4], [9, 10, 11, 12]][..],
        ),
    ];
    for (id, format, pixels, glyphs, first_pixels) in cases {
        let binding = binding(1, 2, 2, format, [2, 2], Content::Public);
        let upload = Upload::new(
            ImageUpload {
                id,
                width: 2,
                height: 2,
                logical_width: 2,
                logical_height: 2,
                pixels,
                glyphs,
            },
            binding,
        )
        .unwrap();
        let mut storage = [0x5a; 132];
        assert_eq!(
            upload.stage(&mut storage[..127]),
            Err(GraphicsError::Capacity)
        );
        assert_eq!(storage, [0x5a; 132]);
        assert_eq!(upload.stage(&mut storage), Ok(128));
        assert_eq!(&storage[0..4], &first_pixels[1]);
        assert_eq!(&storage[64..68], &first_pixels[0]);
        let row_bytes = 2 * format.bytes();
        assert!(
            storage[row_bytes..64]
                .iter()
                .chain(&storage[64 + row_bytes..128])
                .all(|v| *v == 0)
        );
        assert_eq!(&storage[128..], &[0x5a; 4]);
    }
    let bad = ImageUpload {
        id: ImageId::FONT,
        width: 2,
        height: 2,
        logical_width: 2,
        logical_height: 2,
        pixels: ImagePixels::Alpha(&[1; 4]),
        glyphs: Some(GlyphMap(&[(1, 1, 2, 1)])),
    };
    assert!(matches!(
        Upload::new(
            bad,
            binding(0, 2, 2, Format::Alpha8, [2, 2], Content::Public)
        ),
        Err(GraphicsError::Invalid)
    ));
}

#[test]
fn late_errors_resource_aliases_private_pixels_and_capacity_never_return_a_plan() {
    let (mut bindings, font) = resources();
    let mut commands = [Command::EMPTY; 4];
    let mut frame = SceneFrame::new(&mut commands, 7);
    frame.push(Command::EMPTY);
    frame.push(Command::Draw(Draw {
        bounds: Rect::new(1, 2, 12, 12),
        clip: Rect::new(0, 0, 480, 800),
        alpha: 255,
        ..Draw::default()
    }));
    assert!(Plan::prepare(&frame, &bindings, &font, 7, 4, capacity()).is_ok());
    assert!(Plan::prepare(&frame, &bindings, &font, 6, 4, capacity()).is_err());
    assert!(Plan::prepare(&frame, &bindings, &font, 7, 4, Demand::default()).is_err());
    let original = bindings[8];
    bindings[8] = bindings[0]; // resolved feedback through a different image id
    assert!(Plan::prepare(&frame, &bindings, &font, 7, 4, capacity()).is_err());
    bindings[8] = original;
    let mut private = bindings[0].unwrap().surface();
    private.content = Content::Private { epoch: 7 };
    let (region, offset) = bindings[0].unwrap().region();
    bindings[0] = Some(Binding::new(region, offset, private, [480, 800]).unwrap());
    assert!(matches!(
        Plan::prepare(&frame, &bindings, &font, 7, 4, capacity()),
        Err(GraphicsError::Unsupported)
    ));
    let (bindings, font) = resources();
    frame.push(Command::Draw(Draw {
        primitive: Primitive::Glyph,
        image: ImageId::FONT,
        parameters: [i32::MAX, 0, 0, 0, 0, 0],
        ..Draw::default()
    }));
    assert!(Plan::prepare(&frame, &bindings, &font, 7, 4, capacity()).is_err());
}

#[test]
fn blur_aliases_quality_changes_and_full_scene_overflow_are_rejected() {
    let (mut bindings, font) = resources();
    let mut commands = [Command::EMPTY; 4];
    let mut frame = SceneFrame::new(&mut commands, 0);
    frame.push(Command::EMPTY);
    frame.push(Command::Blur {
        source: ImageId::SCENE,
        target: ImageId::MODAL,
        radius: 0,
        divisor: 4,
    });
    assert!(Plan::prepare(&frame, &bindings, &font, 0, 4, capacity()).is_ok());
    bindings[7] = bindings[3];
    assert!(Plan::prepare(&frame, &bindings, &font, 0, 4, capacity()).is_err());
    let (bindings, font) = resources();
    frame.push(Command::Blur {
        source: ImageId::SCENE,
        target: ImageId::MODAL,
        radius: 16,
        divisor: 8,
    });
    assert!(Plan::prepare(&frame, &bindings, &font, 0, 4, capacity()).is_err());
    frame.push(Command::EMPTY);
    frame.push(Command::EMPTY);
    assert!(matches!(
        Plan::prepare(&frame, &bindings, &font, 0, 4, capacity()),
        Err(GraphicsError::Capacity)
    ));
}

#[test]
fn compact_staging_preserves_native_order_padding_and_transactional_capacity() {
    let (bindings, font) = resources();
    let mut commands = [Command::EMPTY; 4];
    let mut frame = SceneFrame::new(&mut commands, 0);
    frame.push(Command::EMPTY);
    let a = Draw {
        bounds: Rect::new(1, 2, 12, 12),
        clip: Rect::new(0, 0, 480, 800),
        alpha: 255,
        top: 0x012345,
        ..Draw::default()
    };
    let b = Draw {
        primitive: Primitive::Glyph,
        image: ImageId::FONT,
        parameters: [0; 6],
        ..a
    };
    frame.push(Command::Draw(a));
    frame.push(Command::Draw(b));
    let plan = Plan::prepare(&frame, &bindings, &font, 0, 4, capacity()).unwrap();
    assert_eq!(plan.demand().instance_bytes, 128 + 88);
    let mut short = [0x55_u32; 53];
    assert_eq!(
        plan.write_instances(&mut short),
        Err(GraphicsError::Capacity)
    );
    assert_eq!(short, [0x55; 53]);
    let mut words = [0xffff_u32; 64];
    assert_eq!(plan.write_instances(&mut words), Ok(54));
    assert_eq!(&words[..22], Instance::new(a, &font).unwrap().words());
    assert_eq!(&words[22..32], &[0; 10]);
    assert_eq!(&words[32..54], Instance::new(b, &font).unwrap().words());
    assert_eq!(&words[54..], &[0xffff; 10]);
}

#[test]
fn native_pass_chain_preserves_painter_order_and_clear_only_output() {
    let layout = claimed_layout();
    let bindings = layout.bindings(0).unwrap();
    let (_, font) = layout_config();
    let mut commands = [Command::EMPTY; 4];
    let mut frame = SceneFrame::new(&mut commands, 1);
    frame.push(Command::Begin {
        target: ImageId::SCENE,
        clear: 0x7f123456,
    });
    let draw = Draw {
        bounds: Rect::new(1, 2, 12, 12),
        clip: Rect::new(0, 0, 480, 800),
        alpha: 255,
        ..Draw::default()
    };
    frame.push(Command::Draw(draw));
    frame.push(Command::Draw(Draw {
        primitive: Primitive::Image,
        image: ImageId::LOGO,
        source: Rect::new(0, 0, 28, 28),
        ..draw
    }));
    frame.push(Command::Begin {
        target: ImageId::OUTPUT,
        clear: 0xff112233,
    });
    let plan = Plan::prepare(&frame, &bindings, &font, 1, 4, capacity()).unwrap();
    let (arena, library) = (layout.arena(), layout.programs());
    let mut packets = [0x55; 560];
    let mut inputs = [0x55; 70];
    let mut passes = [Pass::default(); 2];
    let short = arena.encode(
        &plan,
        library,
        Staging {
            commands: &mut packets[..550],
            inputs: &mut inputs,
            passes: &mut passes,
        },
    );
    assert!(matches!(short, Err(GraphicsError::Capacity)));
    assert_eq!(packets, [0x55; 560]);
    assert_eq!(inputs, [0x55; 70]);
    let encoded = arena
        .encode(
            &plan,
            library,
            Staging {
                commands: &mut packets,
                inputs: &mut inputs,
                passes: &mut passes,
            },
        )
        .unwrap();
    assert_eq!(
        encoded.usage(),
        Usage {
            commands: 4416,
            inputs: 280,
            varyings: 1152,
            passes: 2
        }
    );
    assert_eq!(encoded.passes()[0].geometry_head(), Some(0x100940));
    assert_eq!(encoded.passes()[0].fragment_head(), 0x1004c0);
    assert_eq!(encoded.passes()[1].geometry_head(), None);
    assert_eq!(encoded.passes()[1].fragment_head(), 0x100700);
    for line in include_str!("../../reference/gpu-scene-chain.hex").lines() {
        let mut words = line
            .split_whitespace()
            .map(|v| u64::from_str_radix(v, 16).unwrap());
        let offset = (words.next().unwrap() - 0x100000) as usize / 8;
        let expected: Vec<_> = words.collect();
        assert_eq!(&packets[offset..offset + 4], expected);
    }
    let word = |byte: usize| packets[byte / 8];
    // Retained rendering and upload use inverted rows; panel projection does
    // not. The packed clear is RGBA even when framebuffer writeback is BGRA.
    assert!((f32::from_bits((word(0x4c0 + 544) >> 32) as u32)) > 0.0);
    assert!((f32::from_bits((word(0x700 + 544) >> 32) as u32)) < 0.0);
    assert_eq!(word(0x4c0 + 64 + 7 * 8), 0x100600);
    assert_eq!(word(0x700 + 64 + 7 * 8), 0);
    assert_eq!(word(0x700 + 64 + 22 * 8), 0xff332211_ff332211);
    assert_eq!(&packets[552..], &[0x55; 8]);
}

struct Tables {
    span: Region,
    words: Vec<u64>,
    writes: usize,
    publications: usize,
    corrupt_readback: bool,
}

impl Memory for Tables {
    fn base(&self) -> u64 {
        self.span.start
    }
    fn words(&self) -> usize {
        self.words.len()
    }
    fn read(&mut self, index: usize) -> Result<u64, MemoryError> {
        let word = *self.words.get(index).ok_or(MemoryError::Bounds)?;
        Ok(word ^ u64::from(self.corrupt_readback && index == 0))
    }
    fn write(&mut self, index: usize, value: u64) -> Result<(), MemoryError> {
        *self.words.get_mut(index).ok_or(MemoryError::Bounds)? = value;
        self.writes += 1;
        Ok(())
    }
    fn publish(&mut self) {
        self.publications += 1;
    }
}

#[test]
fn mapped_scene_owns_every_page_and_reuses_the_three_inherited_outputs() {
    let layout = claimed_layout();
    let span = layout.tables();
    let mut tables = Tables {
        span,
        words: vec![0; span.size as usize / 8],
        writes: 0,
        publications: 0,
        corrupt_readback: false,
    };
    layout.stage_tables(&mut tables).unwrap();
    assert_eq!(tables.writes, tables.words.len());
    assert_eq!(tables.publications, 1);
    let decode = |va: u64| {
        let mut table = span.start;
        for shift in [39, 30, 21] {
            let entry = tables.words[((table - span.start) / 8 + ((va >> shift) & 511)) as usize];
            if entry & 3 != 3 {
                return entry;
            }
            table = entry & !4095;
        }
        tables.words[((table - span.start) / 8 + ((va >> 12) & 511)) as usize]
    };
    assert_eq!(decode(0), 2);
    let mut gpu_bytes = 0;
    let mut local_bytes = 0;
    let mut outputs = 0;
    let mut last_va = 0;
    let mut last_end = span.start + span.size + 4096;
    for mapping in layout.mappings() {
        assert!(mapping.virtual_start > last_va);
        assert_eq!(decode(mapping.virtual_start - 4096), 2);
        last_va = mapping.virtual_start + mapping.physical.size;
        assert_eq!(decode(last_va), 2);
        gpu_bytes += mapping.physical.size;
        if let Use::Output(index) = mapping.purpose {
            assert_eq!(
                mapping.physical,
                Region::new(0x7f140000 + index as u64 * 4096000, 4096000).unwrap()
            );
            let output = layout.bindings(index).unwrap()[0].unwrap();
            assert_eq!(output.surface().format, Format::Bgra8);
            outputs += 1;
        } else {
            assert_eq!(mapping.physical.start, last_end);
            last_end += mapping.physical.size;
            assert!(layout.owned().contains(mapping.physical));
            local_bytes += mapping.physical.size;
        }
        let flags = match mapping.purpose {
            Use::Code => 0x4d,
            Use::Texture(1 | 4 | 5 | 8) | Use::Inputs => (1 << 54) | 0x4d,
            _ => (1 << 54) | 0x3cd,
        };
        // Independent original-kernel oracle: 0x3220c produces RW/NX,
        // inner-shareable leaves. Read-only resources retain their original
        // attributes. The production and public lab use the same policy.
        // Check every page through the actual mapping traversal.
        for offset in (0..mapping.physical.size).step_by(4096) {
            assert_eq!(
                decode(mapping.virtual_start + offset),
                (mapping.physical.start + offset) | flags
            );
        }
    }
    assert_eq!(outputs, 3);
    assert_eq!(layout.owned().size, local_bytes + span.size + 4096);
    assert_eq!(gpu_bytes - local_bytes, 3 * 4096000);
    eprintln!(
        "scene claim {} bytes, tables {} bytes, inherited {} bytes",
        layout.owned().size,
        span.size,
        gpu_bytes - local_bytes
    );
    tables.corrupt_readback = true;
    assert!(matches!(
        layout.stage_tables(&mut tables),
        Err(MemoryError::Changed)
    ));
}

#[test]
fn scene_mapping_rejects_foreign_ram_live_claims_and_short_reservations() {
    let owner = Region::new(0x40080000, 0xc800000).unwrap();
    let available = Region::new(0x48200000, 48 * 1024 * 1024).unwrap();
    let inherited = Region::new(0x7f140000, 0xdb0000).unwrap();
    let (config, _) = layout_config();
    for (owner, available, occupied, inherited) in [
        (
            owner,
            Region::new(available.start, 4096).unwrap(),
            None,
            inherited,
        ),
        (
            Region::new(0x40080000, 4096).unwrap(),
            available,
            None,
            inherited,
        ),
        (
            owner,
            available,
            Some(Region::new(available.start + 4096, 4096).unwrap()),
            inherited,
        ),
        (
            owner,
            available,
            None,
            Region::new(inherited.start, 4096000).unwrap(),
        ),
    ] {
        assert!(Layout::claim_public(owner, available, occupied, inherited, config).is_err());
    }
    let layout = claimed_layout();
    let mut wrong = Tables {
        span: layout.tables(),
        words: vec![0],
        writes: 0,
        publications: 0,
        corrupt_readback: false,
    };
    assert!(matches!(
        layout.stage_tables(&mut wrong),
        Err(MemoryError::Bounds)
    ));
    assert_eq!(wrong.writes, 0);
}
