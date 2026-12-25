use gen_graphics::cpu::{Kernel, Portable, blend, wallpaper_span};
#[test]
fn fused_wallpaper_keeps_both_rounding_steps_and_all_endpoints() {
    let a: Vec<u32> = (0..71u32).map(|i| i.wrapping_mul(0x91ae178d)).collect();
    let b: Vec<u32> = a.iter().map(|p| p.rotate_left(17)).collect();
    for blur in 0..=255 {
        for dark in [0, 1, 89, 127, 217, 254, 255] {
            let mut p = [0xbadc0ffe; 73];
            wallpaper_span(&Portable, &mut p[1..72], &a, &b, blur, dark);
            for i in 0..71 {
                assert_eq!(p[i + 1], blend(blend(a[i], b[i], blur), 0, dark));
            }
            assert_eq!(p[0], 0xbadc0ffe);
            assert_eq!(p[72], 0xbadc0ffe);
        }
    }
}
#[test]
fn unsupported_or_invalid_prefix_falls_back_and_short_sources_never_write() {
    struct Invalid;
    impl Kernel for Invalid {
        fn wallpaper(&self, _: &mut [u32], _: &[u32], _: &[u32], _: u8, _: u8) -> usize {
            usize::MAX
        }
    }
    let mut p = [0xabcdef; 40];
    wallpaper_span(&Invalid, &mut p, &[0x112233; 40], &[0x445566; 40], 123, 91);
    assert!(
        p.iter()
            .all(|&p| p == blend(blend(0x112233, 0x445566, 123), 0, 91))
    );
    let old = p;
    wallpaper_span(&Portable, &mut p, &[0; 39], &[0; 40], 123, 91);
    assert_eq!(p, old);
}

mod parallax {
    use gen_graphics::wallpaper::Offset;

    #[test]
    fn page_pose_is_bounded_symmetric_reversible_and_static_when_reduced() {
        for p in 0..=1024 {
            let left = Offset::page(1024 - p, false);
            let right = Offset::page(1024 + p, false);
            assert_eq!(left.x, -right.x);
            assert_eq!(left.y, right.y);
            assert!((-18..=18).contains(&left.x));
            assert!((0..=6).contains(&left.y));
            assert_eq!(Offset::page(1024 + p, true), Offset::default());
            if p > 0 {
                let prev = Offset::page(1024 + p - 1, false);
                assert!((right.x - prev.x).abs() <= 1);
                assert!((right.y - prev.y).abs() <= 1);
            }
        }
        assert_eq!(Offset::page(1024, false), Offset::default());
        assert_eq!(Offset::page(i32::MIN, false), Offset { x: -18, y: 6 });
        assert_eq!(Offset::page(i32::MAX, false), Offset { x: 18, y: 6 });
    }
}
