use gen_graphics::{Command, Primitive, SceneFrame};
use gen_ui::{Canvas, Rect};
#[test]
fn shadows_leave_the_whole_interior_untouched_and_have_bounded_falloff() {
    let mut pixels = vec![0xffffff; 128 * 128];
    let r = Rect::new(24, 24, 80, 80);
    Canvas::new(&mut pixels, 128, 128)
        .unwrap()
        .shadow(r, 16, 8, 100);
    for y in 24..104 {
        for x in 40..88 {
            assert_eq!(pixels[y * 128 + x], 0xffffff);
        }
    }
    let brightness = |x: usize| pixels[64 * 128 + x] & 255;
    assert!(brightness(23) < brightness(19));
    assert!(brightness(19) < brightness(16));
    assert_eq!(brightness(15), 255);
    assert_eq!(brightness(24), 255);
    assert_eq!(pixels[18 * 128 + 18], 0xffffff); // beyond the rounded penumbra
}
#[test]
fn profile_and_opacity_are_effective_and_gpu_strips_do_not_cover_the_rectangular_core() {
    for mode in gen_system::graphics::Mode::ALL {
        let mut p = vec![0x98badc; 128 * 128];
        let mut c = Canvas::new(&mut p, 128, 128)
            .unwrap()
            .with_graphics_mode(mode);
        c.opacity = 0;
        c.shadow(Rect::new(24, 24, 80, 80), 16, 8, 90);
        assert!(p.iter().all(|&p| p == 0x98badc));
        let mut commands = [Command::EMPTY; 16];
        let mut scene = SceneFrame::new(&mut commands, 1);
        Canvas::recording(&mut scene, 128, 128)
            .unwrap()
            .with_graphics_mode(mode)
            .shadow(Rect::new(24, 24, 80, 80), 16, 8, 90);
        let draws: Vec<_> = scene
            .commands()
            .unwrap()
            .iter()
            .filter_map(|c| {
                if let Command::Draw(d) = c {
                    Some(*d)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            draws.len(),
            if mode == gen_system::graphics::Mode::Low {
                0
            } else {
                4
            }
        );
        for (i, d) in draws.iter().enumerate() {
            assert_eq!(d.primitive, Primitive::Shadow);
            assert_eq!(
                d.clip.intersection(Rect::new(40, 40, 48, 48)).w
                    * d.clip.intersection(Rect::new(40, 40, 48, 48)).h,
                0
            );
            for other in &draws[..i] {
                assert_eq!(
                    d.clip.intersection(other.clip).w * d.clip.intersection(other.clip).h,
                    0
                );
            }
        }
    }
}
#[test]
fn clipped_and_translated_shadows_never_touch_guarded_pixels() {
    let mut p = vec![0xabcdef; 64 * 64 + 17];
    let mut c = Canvas::new(&mut p, 64, 64).unwrap();
    c.offset_x = -9;
    c.offset_y = 11;
    c.clip_content(Rect::new(5, 3, 18, 21));
    let clip = c.clip();
    c.shadow(Rect::new(-4, -5, 31, 32), 12, 7, 100);
    for y in 0..64 {
        for x in 0..64 {
            if !clip.contains(x, y) {
                assert_eq!(p[y as usize * 64 + x as usize], 0xabcdef);
            }
        }
    }
    assert!(p[4096..].iter().all(|&p| p == 0xabcdef));
}
