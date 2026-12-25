use gen_graphics::glass::{Glass, PROFILE_ONE, profile, reflection_alpha};

#[test]
fn concentration_continuously_narrows_the_crown_without_growing_work_or_touching_strength() {
    for radius in [2, 4, 12, 26, 44, 64, 2048] {
        let original = Glass::new(60, 0x202226, 7).geometry(radius);
        let mut previous = original.edge_q8 + 1;
        for concentration in 0..=100 {
            let glass = Glass::new(60, 0x202226, 7).with_concentration(concentration);
            let shape = glass.geometry(radius);
            assert!((512..=original.edge_q8).contains(&shape.edge_q8));
            assert!(shape.edge_q8 <= previous);
            assert_eq!(shape.edge, (shape.edge_q8 + 255) / 256);
            assert_eq!(shape.thickness_q8, shape.edge_q8 * 120 / 100);
            assert_eq!(shape.fraction(0), 1024);
            assert_eq!(shape.fraction(shape.edge_q8), 0);
            assert_eq!(shape.fraction(i32::MIN), 1024);
            assert_eq!(shape.fraction(i32::MAX), 0);
            assert_eq!(glass.strength(), 60);
            assert_eq!((glass.tint, glass.tint_alpha), (0x202226, 7));
            previous = shape.edge_q8;
        }
        assert_eq!(previous, 512);
    }
    let widths: std::collections::BTreeSet<_> = (0..=100)
        .map(|v| {
            Glass::new(60, 0, 0)
                .with_concentration(v)
                .geometry(44)
                .edge_q8
        })
        .collect();
    assert_eq!(
        widths.len(),
        101,
        "all 101 positions have subpixel optical precision"
    );
    assert_eq!(
        Glass::new(60, 0, 0).with_concentration(255).concentration(),
        100
    );
}

#[test]
fn integer_profile_tracks_snell_and_schlick_and_is_monotonic() {
    let mut previous = (0, 0);
    for t in 0..=1024 {
        let actual = profile(t);
        assert!(actual.0 >= previous.0 && actual.1 >= previous.1);
        let fraction = f64::from(t) / 1024.;
        let s = 0.98 * fraction * (2. - fraction);
        let nz = (1. - s * s).sqrt();
        let eta = 1. / 1.5;
        let c = (1. - eta * eta * s * s).sqrt() - eta * nz;
        let displacement = c * s / (eta + c * nz);
        let fresnel = 0.96 * (1. - nz).powi(5);
        for (fixed, reference) in [(actual.0, displacement), (actual.1, fresnel)] {
            // Less than 0.9% absolute error, including the steep grazing rim.
            assert!((f64::from(fixed) / f64::from(PROFILE_ONE) - reference).abs() < 0.009);
        }
        previous = actual;
    }
    assert_eq!(profile(i32::MIN), (0, 0));
    assert_eq!(profile(i32::MAX), profile(1024));
}

#[test]
fn material_bounds_optical_cost_and_sanitizes_color() {
    let glass = Glass::new(255, 0xff123456, 80);
    assert_eq!(glass.strength(), 100);
    assert_eq!(glass.tint, 0x123456);
    assert_eq!(glass.with_roughness(160).roughness, 160);
    for (radius, edge) in [(2, 2), (16, 8), (24, 12), (32, 16), (44, 18), (64, 18)] {
        assert_eq!(glass.geometry(radius).edge, edge);
    }
    for radius in [i32::MIN, 0, 1, 16, 32, 2048, i32::MAX] {
        let geometry = glass.geometry(radius);
        assert!((2..=18).contains(&geometry.edge));
        assert!((0..=36 * 256).contains(&geometry.thickness_q8));
        assert_eq!(Glass::new(0, 0, 0).geometry(radius).thickness_q8, 0);
    }
}

#[test]
fn reflection_is_neutral_bounded_and_absent_at_flat_center() {
    for strength in 0..=100 {
        assert_eq!(reflection_alpha(0, strength), 0);
        for t in 0..=1024 {
            let alpha = reflection_alpha(profile(t).1, strength);
            assert!(alpha <= 96);
            if strength == 0 {
                assert_eq!(alpha, 0);
            }
        }
    }
    assert_eq!(reflection_alpha(PROFILE_ONE, 100), 96);
    assert_eq!(reflection_alpha(i32::MAX, 255), 96);
    assert_eq!(reflection_alpha(-1, 85), 0);
}

#[test]
fn neutral_surface_reflection_is_folded_once_and_preserves_clear_flat_and_opaque_endpoints() {
    for strength in [0, 1, 45, 85, 100] {
        for alpha in [0, 14, 32, 56, 255] {
            let base = Glass::new(strength, 0x202226, alpha);
            let coated = base.with_surface_reflection();
            assert_eq!(coated.strength(), strength);
            assert!(coated.tint_alpha >= alpha);
            if alpha == 0 || strength == 0 {
                assert_eq!(coated, base);
            }
            if alpha == 255 {
                assert_eq!(coated.tint_alpha, 255);
            }
            for shift in [0, 8, 16] {
                assert!(((coated.tint >> shift) & 255) >= ((base.tint >> shift) & 255));
            }
        }
    }
    // The original dark neutral role admits visible ambient light at its
    // unchanged strength/density, while remaining a translucent material.
    let material = Glass::new(85, 0x202226, 56).with_surface_reflection();
    assert_eq!((material.tint, material.tint_alpha), (0x3b3d40, 63));
    assert!(material.tint > 0x202226);
    assert!(material.tint_alpha < 80);
}
