use gen_graphics::{
    batch::{Batches, Step, source, texture_key},
    *,
};

#[test]
fn presentation_atlases_do_not_alias_quality_textures_or_accept_arbitrary_ids() {
    for slot in 0..ImageId::PRESENTATION_COUNT {
        let id = ImageId(ImageId::PRESENTATION_BASE + slot);
        for divisor in [4, 8, 16] {
            assert_eq!(texture_key(id, divisor), Ok(usize::from(id.0)));
        }
    }
    for id in [16, 18, 23, 39, 48, u16::MAX] {
        assert!(texture_key(ImageId(id), 4).is_err());
    }
    assert_eq!(texture_key(ImageId::FROST, 8), Ok(18));
    assert_eq!(texture_key(ImageId::FROST, 16), Ok(34));
}

#[test]
fn batches_preserve_every_draw_and_pass_barrier_in_order() {
    let mut commands = vec![Command::EMPTY];
    for n in 0..777 {
        commands.push(Command::Draw(Draw {
            bounds: Rect::new(n, 2, 20, 20),
            alpha: 255,
            image: ImageId(n as u16),
            ..Draw::default()
        }));
    }
    commands.push(Command::Blur {
        source: ImageId::SCENE,
        target: ImageId::MODAL,
        radius: 18,
        divisor: 4,
    });
    commands.push(Command::Draw(Draw {
        primitive: Primitive::Image,
        image: ImageId::LOGO,
        ..Draw::default()
    }));
    commands.push(Command::Draw(Draw {
        primitive: Primitive::Layer,
        image: ImageId(9),
        ..Draw::default()
    }));
    commands.push(Command::Begin {
        target: ImageId::OUTPUT,
        clear: 0xff010203,
    });
    let mut restored = Vec::new();
    let mut counts = Vec::new();
    for step in Batches::new(&commands, 256).unwrap() {
        match step {
            Step::Draw(draws) => {
                counts.push(draws.len());
                assert!(!draws.is_empty());
                for draw in draws.draws() {
                    assert_eq!(draws.pipeline(), instance::pipeline(&draw));
                    assert_eq!(draws.source(), source(&draw));
                    restored.push(Command::Draw(draw));
                }
            }
            Step::Begin { target, clear } => restored.push(Command::Begin { target, clear }),
            Step::Blur {
                source,
                target,
                radius,
                divisor,
            } => restored.push(Command::Blur {
                source,
                target,
                radius,
                divisor,
            }),
        }
    }
    assert_eq!(restored, commands);
    assert_eq!(counts, [256, 256, 256, 9, 1, 1]);
}

#[test]
fn texture_pipeline_and_quality_aliases_never_mix() {
    let commands: Vec<_> = [
        (Primitive::Image, 1),
        (Primitive::Image, 2),
        (Primitive::Glyph, 4),
        (Primitive::Glass, 2),
        (Primitive::Backdrop, 1),
        (Primitive::Layer, 9),
    ]
    .into_iter()
    .map(|(primitive, image)| {
        Command::Draw(Draw {
            primitive,
            image: ImageId(image),
            ..Draw::default()
        })
    })
    .collect();
    assert_eq!(Batches::new(&commands, 8192).unwrap().count(), 6);
    for divisor in [4, 8, 16] {
        for id in 0..=15 {
            let expected = id as usize
                + if [2, 3, 7].contains(&id) {
                    match divisor {
                        8 => 16,
                        16 => 32,
                        _ => 0,
                    }
                } else {
                    0
                };
            assert_eq!(texture_key(ImageId(id), divisor), Ok(expected));
        }
    }
    for divisor in [0, 1, 2, 3, 5, 255] {
        assert!(texture_key(ImageId(1), divisor).is_err());
    }
    for id in [16, 39, 48, u16::MAX] {
        assert!(texture_key(ImageId(id), 4).is_err());
    }
    for maximum in [0, MAX_COMMANDS + 1, usize::MAX] {
        assert!(Batches::new(&commands, maximum).is_err());
    }
    assert!(Batches::new(&vec![Command::EMPTY; MAX_COMMANDS + 1], 1).is_err());
    assert_eq!(Batches::new(&[], 1).unwrap().count(), 0);
}

#[test]
fn exact_layer_sampling_preserves_integer_pixels_and_fractional_motion() {
    let layer = Draw {
        primitive: Primitive::Layer,
        image: ImageId(9),
        source: Rect::new(120, 200, 120, 200),
        bounds: Rect::new(120, 200, 120, 200),
        alpha: 255,
        ..Draw::default()
    };
    let aligned = |draws: &[Draw], logical, source, target| {
        let commands: Vec<_> = draws.iter().copied().map(Command::Draw).collect();
        let Some(Step::Draw(batch)) = Batches::new(&commands, 256).unwrap().next() else {
            panic!("draw batch required");
        };
        batch.pixel_aligned_layers(logical, source, target)
    };
    let logical = [480, 800];
    let native = [768, 1280];
    // 8/5 native scale: five logical units are eight pixels. A one-unit
    // translation lies between texels and must retain linear interpolation.
    for delta in [-20, -5, 0, 5, 20] {
        let moved = Draw {
            bounds: Rect::new(120 + delta, 200 - delta, 120, 200),
            alpha: 128,
            clip: Rect::new(137, 211, 50, 60),
            ..layer
        };
        assert!(aligned(&[moved], logical, native, native));
    }
    let fractional = Draw {
        bounds: Rect::new(121, 200, 120, 200),
        ..layer
    };
    assert!(!aligned(&[fractional], logical, native, native));
    assert!(!aligned(&[layer, fractional], logical, native, native));
    assert!(!aligned(&[layer], logical, [384, 640], native));
    assert!(!aligned(&[layer], [0, 800], native, native));
    assert!(!aligned(&[layer], logical, [0, 1280], [0, 1280]));
    assert!(!aligned(
        &[Draw {
            bounds: Rect::new(120, 200, 60, 200),
            ..layer
        }],
        logical,
        native,
        native
    ));
    assert!(!aligned(
        &[Draw {
            primitive: Primitive::Glyph,
            ..layer
        }],
        logical,
        native,
        native
    ));
    let extreme = Draw {
        bounds: Rect::new(i32::MAX, 0, 120, 200),
        source: Rect::new(i32::MIN, 0, 120, 200),
        ..layer
    };
    assert!(!aligned(&[extreme], [1; 2], [u32::MAX; 2], [u32::MAX; 2]));
}

#[test]
fn paired_optical_batches_split_on_either_source_and_keep_order() {
    let commands: Vec<_> = [(1, 2), (1, 2), (1, 3), (6, 3), (6, 3)]
        .into_iter()
        .map(|(sharp, filtered)| {
            Command::Draw(Draw {
                primitive: Primitive::Glass,
                image: ImageId(sharp),
                parameters: [
                    32,
                    4352,
                    10,
                    85,
                    32,
                    gen_graphics::glass::sampling(ImageId(filtered), 24),
                ],
                ..Draw::default()
            })
        })
        .collect();
    let batches: Vec<_> = Batches::new(&commands, 256)
        .unwrap()
        .map(|step| {
            let Step::Draw(draws) = step else {
                panic!("draw only")
            };
            (draws.source(), draws.secondary_source(), draws.len())
        })
        .collect();
    assert_eq!(
        batches,
        [
            (ImageId(1), ImageId(2), 2),
            (ImageId(1), ImageId(3), 1),
            (ImageId(6), ImageId(3), 2)
        ]
    );
}
