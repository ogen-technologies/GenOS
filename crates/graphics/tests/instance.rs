use gen_graphics::{Draw, GlyphMap, GraphicsError, ImageId, Primitive, Rect, instance::*};

#[test]
fn optical_instances_normalize_legacy_width_and_keep_subpixel_concentration_in_88_bytes() {
    let draw = Draw {
        primitive: Primitive::Glass,
        bounds: Rect::new(0, 0, 88, 88),
        source: Rect::new(0, 0, 88, 88),
        image: ImageId::WALLPAPER,
        parameters: [44, 1024, 18, 60, 7, 0],
        ..Draw::default()
    };
    let legacy = Instance::new(draw, &GlyphMap::default()).unwrap();
    let q8 = Instance::new(
        Draw {
            parameters: [44, 1024, 4608, 60, 7, 0],
            ..draw
        },
        &GlyphMap::default(),
    )
    .unwrap();
    assert_eq!(legacy, q8);
    assert_eq!(q8.words()[8], 4608);
    assert_eq!(core::mem::size_of::<Instance>(), 88);
    for edge in [512, 513, 771, 1297, 4608] {
        let instance = Instance::new(
            Draw {
                parameters: [44, 1024, edge, 60, 7, 0],
                ..draw
            },
            &GlyphMap::default(),
        )
        .unwrap();
        assert_eq!(instance.words()[8], edge as u32);
    }
    for edge in [i32::MIN, -1, 0, 1, 19, 256, 511, 4609, i32::MAX] {
        assert_eq!(
            Instance::new(
                Draw {
                    parameters: [44, 1024, edge, 60, 7, 0],
                    ..draw
                },
                &GlyphMap::default()
            ),
            Err(GraphicsError::Invalid)
        );
    }
}

#[test]
fn exterior_shadow_has_a_bounded_geometry_contract() {
    let d = Draw {
        primitive: Primitive::Shadow,
        bounds: Rect::new(10, 20, 300, 500),
        parameters: [36, 8, 0, 0, 0, 0],
        ..Draw::default()
    };
    assert_eq!(pipeline(&d), Pipeline::Geometry);
    assert!(Instance::new(d, &GlyphMap::default()).is_ok());
    for invalid in [
        Draw {
            parameters: [36, 0, 0, 0, 0, 0],
            ..d
        },
        Draw {
            parameters: [36, 25, 0, 0, 0, 0],
            ..d
        },
        Draw {
            parameters: [2, 8, 0, 0, 0, 0],
            ..d
        },
        Draw {
            parameters: [160, 8, 0, 0, 0, 0],
            ..d
        },
        Draw {
            parameters: [36, 8, 1, 0, 0, 0],
            ..d
        },
        Draw {
            bounds: Rect::new(0, 0, 4097, 500),
            ..d
        },
    ] {
        assert_eq!(
            Instance::new(invalid, &GlyphMap::default()),
            Err(GraphicsError::Invalid)
        );
    }
}

#[test]
fn fast_path_keeps_rounded_images_and_optical_glass_on_their_own_pipeline() {
    let image = Draw {
        primitive: Primitive::Image,
        ..Draw::default()
    };
    assert_eq!(pipeline(&image), Pipeline::Texture);
    assert_eq!(
        pipeline(&Draw {
            parameters: [1, 0, 0, 0, 0, 0],
            ..image
        }),
        Pipeline::Geometry
    );
    assert_eq!(
        pipeline(&Draw {
            primitive: Primitive::Glass,
            ..image
        }),
        Pipeline::Glass
    );
    // Glyph parameter zero is an atlas index, never a corner radius.
    assert_eq!(
        pipeline(&Draw {
            primitive: Primitive::Glyph,
            parameters: [123, 0, 0, 0, 0, 0],
            ..image
        }),
        Pipeline::Texture
    );
}

#[test]
fn only_untinted_rectangular_premultiplied_surfaces_use_layer_blending() {
    let layer = Draw {
        primitive: Primitive::Layer,
        image: ImageId(9),
        bounds: Rect::new(-30, 100, 60, 80),
        source: Rect::new(0, 100, 60, 80),
        ..Draw::default()
    };
    for alpha in 0..=255 {
        assert_eq!(pipeline(&Draw { alpha, ..layer }), Pipeline::Layer);
        assert!(Instance::new(Draw { alpha, ..layer }, &GlyphMap::default()).is_ok());
    }
    for slot in 0..ImageId::PRESENTATION_COUNT {
        assert!(
            Instance::new(
                Draw {
                    image: ImageId(ImageId::PRESENTATION_BASE + slot),
                    ..layer
                },
                &GlyphMap::default()
            )
            .is_ok()
        );
    }
    for invalid in [
        Draw {
            image: ImageId::FONT,
            ..layer
        },
        Draw {
            source: Rect::new(-1, 100, 60, 80),
            ..layer
        },
        Draw {
            source: Rect::new(0, 100, 120, 80),
            ..layer
        },
        Draw {
            source: Rect::new(i32::MAX, 100, 60, 80),
            ..layer
        },
        Draw {
            top: 0xffffff,
            ..layer
        },
        Draw {
            bottom: 0xffffff,
            ..layer
        },
        Draw {
            parameters: [8, 0, 0, 0, 0, 0],
            ..layer
        },
        Draw {
            parameters: [0, 23, 0, 0, 0, 0],
            ..layer
        },
    ] {
        assert_eq!(
            Instance::new(invalid, &GlyphMap::default()),
            Err(GraphicsError::Invalid)
        );
    }
    // Images and glyphs retain their own coverage convention.
    assert_eq!(
        pipeline(&Draw {
            primitive: Primitive::Glyph,
            ..layer
        }),
        Pipeline::Texture
    );
    assert_eq!(
        pipeline(&Draw {
            primitive: Primitive::Image,
            ..layer
        }),
        Pipeline::Texture
    );
}

#[test]
fn wire_preserves_signed_geometry_fixed_point_and_coverage() {
    let draw = Draw {
        primitive: Primitive::Line,
        bounds: Rect::new(-13, 29, 44, 56),
        top: 0xfe123456,
        bottom: 0x01fedcba,
        alpha: 127,
        parameters: [-256, 512, 768, -1024, 384, 0],
        clip: Rect::new(-10, -20, 480, 1068),
        source: Rect::new(4, 7, 80, 90),
        ..Draw::default()
    };
    let actual = Instance::new(draw, &GlyphMap::default()).unwrap();
    assert_eq!(
        actual.words(),
        &[
            (-13i32) as u32,
            29,
            44,
            56,
            0x7f563412,
            0x7fbadcfe,
            (-256i32) as u32,
            512,
            768,
            (-1024i32) as u32,
            384,
            0,
            2,
            0,
            (-10i32) as u32,
            (-20i32) as u32,
            470,
            1048,
            4,
            7,
            80,
            90,
        ]
    );
    assert_eq!(core::mem::size_of_val(actual.words()), 88);
}

#[test]
fn all_coverage_values_are_preserved_in_both_colours() {
    for alpha in 0..=255 {
        let data = Instance::new(
            Draw {
                top: 0xff03b27e,
                bottom: 0x00a5c190,
                alpha,
                ..Draw::default()
            },
            &GlyphMap::default(),
        )
        .unwrap();
        assert_eq!(data.words()[4].to_le_bytes(), [3, 178, 126, alpha]);
        assert_eq!(data.words()[5].to_le_bytes(), [165, 193, 144, alpha]);
    }
}

#[test]
fn glyphs_use_checked_atlas_coordinates_not_caller_source_or_parameters() {
    let font = GlyphMap(&[(2, 5, 11, 17), (31, 7, 13, 19)]);
    let mut draw = Draw {
        primitive: Primitive::Glyph,
        parameters: [1, -1, 999, 999, 999, 999],
        source: Rect::new(-999, 0, 1, 1),
        ..Draw::default()
    };
    let instance = Instance::new(draw, &font).unwrap();
    assert_eq!(&instance.words()[6..12], &[0; 6]);
    assert_eq!(&instance.words()[18..], &[31, 7, 13, 19]);
    draw.parameters[0] = -1;
    assert_eq!(Instance::new(draw, &font), Err(GraphicsError::Invalid));
    draw.parameters[0] = 2;
    assert_eq!(Instance::new(draw, &font), Err(GraphicsError::Invalid));
}

#[test]
fn overflowing_clips_are_rejected_before_encoding() {
    for clip in [Rect::new(i32::MAX, 0, 1, 1), Rect::new(0, i32::MIN, 1, -1)] {
        assert_eq!(
            Instance::new(
                Draw {
                    clip,
                    ..Draw::default()
                },
                &GlyphMap::default()
            ),
            Err(GraphicsError::Invalid)
        );
    }
}

#[test]
fn integer_glass_retains_material_limits_and_source_isolation() {
    let draw = Draw {
        primitive: Primitive::Glass,
        image: ImageId::FROST,
        bounds: Rect::new(10, 20, 64, 64),
        source: Rect::new(0, 0, 480, 1068),
        parameters: [32, 3686, 8, 90, 42, 0],
        ..Draw::default()
    };
    assert!(Instance::new(draw, &GlyphMap::default()).is_ok());
    let mut maximum = draw;
    maximum.parameters[1] = gen_graphics::glass::MAX_THICKNESS_Q8;
    maximum.parameters[2] = gen_graphics::glass::MAX_EDGE;
    assert!(Instance::new(maximum, &GlyphMap::default()).is_ok());
    for (field, value) in [(0, 33), (1, 9217), (2, 19), (3, 101), (4, 256), (5, 1)] {
        let mut invalid = draw;
        invalid.parameters[field] = value;
        assert_eq!(
            Instance::new(invalid, &GlyphMap::default()),
            Err(GraphicsError::Invalid)
        );
    }
    assert_eq!(
        Instance::new(
            Draw {
                image: ImageId::OUTPUT,
                ..draw
            },
            &GlyphMap::default()
        ),
        Err(GraphicsError::Invalid)
    );
}

#[test]
fn paired_glass_sources_preserve_the_wire_and_reject_untrusted_resources() {
    use gen_graphics::glass::{filtered_source, sampling};
    let mut draw = Draw {
        primitive: Primitive::Glass,
        image: ImageId::SCENE,
        bounds: Rect::new(10, 20, 64, 64),
        source: Rect::new(0, 0, 480, 800),
        parameters: [32, 4352, 10, 85, 32, sampling(ImageId::MODAL, 24)],
        ..Draw::default()
    };
    assert_eq!(filtered_source(&draw), ImageId::MODAL);
    let instance = Instance::new(draw, &GlyphMap::default()).unwrap();
    assert_eq!(instance.words()[11], 24);
    assert_eq!(core::mem::size_of_val(&instance), 88);
    for id in [
        ImageId::OUTPUT,
        ImageId::FONT,
        ImageId::BLUR_SCRATCH,
        ImageId::VECTOR,
        ImageId(u16::MAX),
    ] {
        draw.parameters[5] = sampling(id, 24);
        assert_eq!(
            Instance::new(draw, &GlyphMap::default()),
            Err(GraphicsError::Invalid)
        );
    }
    draw.parameters = [0, 0, 2, 0, 80, sampling(ImageId::FROST, 160)];
    assert!(Instance::new(draw, &GlyphMap::default()).is_ok());
}

#[test]
fn fused_backdrop_cannot_select_private_sources_or_partial_opaque_geometry() {
    let bounds = Rect::new(0, 0, 480, 1068);
    let base = Draw {
        primitive: Primitive::Backdrop,
        image: ImageId::WALLPAPER,
        bounds,
        clip: bounds,
        source: bounds,
        alpha: 255,
        ..Draw::default()
    };
    assert_eq!(pipeline(&base), Pipeline::Backdrop);
    for x in [-18, 0, 18] {
        for y in [-6, 0, 6] {
            assert!(
                Instance::new(
                    Draw {
                        source: Rect::new(x, y, 480, 1068),
                        ..base
                    },
                    &GlyphMap::default()
                )
                .is_ok()
            );
        }
    }
    for amount in 0..=255 {
        assert!(
            Instance::new(
                Draw {
                    parameters: [amount, 255 - amount, 0, 0, 0, 0],
                    ..base
                },
                &GlyphMap::default()
            )
            .is_ok()
        );
    }
    for invalid in [
        Draw {
            source: Rect::new(19, 0, 480, 1068),
            ..base
        },
        Draw {
            source: Rect::new(0, -7, 480, 1068),
            ..base
        },
        Draw {
            image: ImageId::SCENE,
            ..base
        },
        Draw {
            image: ImageId::FROST,
            ..base
        },
        Draw { alpha: 254, ..base },
        Draw { top: 1, ..base },
        Draw {
            bounds: Rect::new(1, 0, 480, 1068),
            ..base
        },
        Draw {
            source: Rect::new(0, 0, 480, 800),
            ..base
        },
        Draw {
            clip: Rect::new(0, 0, 480, 800),
            ..base
        },
        Draw {
            parameters: [-1, 0, 0, 0, 0, 0],
            ..base
        },
        Draw {
            parameters: [0, 256, 0, 0, 0, 0],
            ..base
        },
        Draw {
            parameters: [0, 0, 1, 0, 0, 0],
            ..base
        },
    ] {
        assert_eq!(
            Instance::new(invalid, &GlyphMap::default()),
            Err(GraphicsError::Invalid)
        );
    }
}
