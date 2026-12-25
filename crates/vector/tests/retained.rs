#![cfg(feature = "compiler")]
use gen_vector::{
    animation::{Clock, Control},
    atlas::{Atlas, Instance, Rect},
    compiler::compile,
    encode,
    raster::{self, Options, Scratch},
    resource::Resource,
};
use std::sync::Arc;

fn resource(source: &str) -> Arc<Resource> {
    Resource::load(&encode(&compile(source).unwrap()).unwrap()).unwrap()
}
const SOLID: &str = r#"<svg viewBox="0 0 24 24"><rect x="1.3" y="2.1" width="20.8" height="18.4" rx="4" fill="currentColor"/></svg>"#;
const MOTION: &str = include_str!("../../../user/counter/icons/activity.svg");

#[test]
fn retained_bands_equal_full_render_across_sources_dimensions_and_animation() {
    let mut scratch = Scratch::default();
    let mut reference = Scratch::default();
    for source in [
        SOLID,
        include_str!("fixtures/geometry.svg"),
        include_str!("fixtures/paint.svg"),
        include_str!("fixtures/radial.svg"),
        MOTION,
        r#"<svg viewBox="0 0 24 24"><g transform="translate(-8.3 -5.7) rotate(21 12 12)" opacity=".6"><rect width="24" height="24" fill="red"/><circle cx="12" cy="12" r="10" fill="blue"/></g></svg>"#,
    ] {
        let r = resource(source);
        for (w, h) in [(1, 1), (17, 31), (48, 48), (128, 17)] {
            let mut actual = vec![0xdeadbeef; w * h];
            let mut expected = actual.clone();
            for time in [0, 437, 1531, 5000] {
                for reduced_motion in [false, true] {
                    let options = Options {
                        time_ms: time,
                        current_color: 0x439fd6b1,
                        reduced_motion,
                    };
                    raster::render(r.document(), w, h, &mut expected, &mut reference, options)
                        .unwrap();
                    // Reversed rows also prove independence from a hidden cursor.
                    for start in (0..h).step_by(4).collect::<Vec<_>>().into_iter().rev() {
                        raster::render_resource_rows(
                            &r,
                            w,
                            h,
                            &mut actual,
                            &mut scratch,
                            options,
                            start..(start + 4).min(h),
                        )
                        .unwrap();
                    }
                    assert!(
                        actual == expected,
                        "{w}x{h}, time={time}, reduced={reduced_motion}"
                    );
                }
            }
        }
    }
}

#[test]
fn plan_identity_is_pinned_and_invalidated_by_every_render_input_and_wipe() {
    let r = resource(MOTION);
    let mut scratch = Scratch::default();
    let mut out = vec![0; 48 * 48];
    let options = Options::default();
    let draw = |r: &Arc<Resource>, w, h, out: &mut [u32], scratch: &mut Scratch, options| {
        raster::render_resource_rows(r, w, h, out, scratch, options, 0..1)
            .unwrap()
            .edges
    };
    assert!(draw(&r, 48, 48, &mut out, &mut scratch, options) > 0);
    assert_eq!(draw(&r, 48, 48, &mut out, &mut scratch, options), 0);
    for options in [
        Options {
            time_ms: 20,
            ..options
        },
        Options {
            time_ms: 20,
            current_color: 0x81ffffff,
            ..options
        },
        Options {
            time_ms: 20,
            current_color: 0x81ffffff,
            reduced_motion: true,
        },
    ] {
        assert!(draw(&r, 48, 48, &mut out, &mut scratch, options) > 0);
        assert_eq!(draw(&r, 48, 48, &mut out, &mut scratch, options), 0);
    }
    // The same area does not make dimensions interchangeable.
    assert!(draw(&r, 96, 24, &mut out, &mut scratch, options) > 0);
    assert!(draw(&r, 48, 48, &mut out, &mut scratch, options) > 0);
    let other = resource(MOTION);
    assert!(draw(&other, 48, 48, &mut out, &mut scratch, options) > 0);
    let weak = Arc::downgrade(&other);
    drop(other);
    assert!(
        weak.upgrade().is_some(),
        "plan pins its source against address reuse"
    );
    scratch.clear_pixels();
    assert!(
        weak.upgrade().is_none(),
        "revocation releases the retained source"
    );
    assert!(draw(&r, 48, 48, &mut out, &mut scratch, options) > 0);
    let borrowed = compile(SOLID).unwrap();
    raster::render(&borrowed, 48, 48, &mut out, &mut scratch, options).unwrap();
    assert!(draw(&r, 48, 48, &mut out, &mut scratch, options) > 0);
    let static_r = resource(SOLID);
    assert!(draw(&static_r, 48, 48, &mut out, &mut scratch, options) > 0);
    assert_eq!(
        draw(
            &static_r,
            48,
            48,
            &mut out,
            &mut scratch,
            Options {
                time_ms: 10000,
                ..options
            }
        ),
        0
    );
    assert!(
        raster::render_resource_rows(&r, usize::MAX, 48, &mut out, &mut scratch, options, 0..1)
            .is_err()
    );
    assert!(
        raster::render_resource_rows(&r, 48, 48, &mut out, &mut scratch, options, 48..49).is_err()
    );
}

fn instance(r: Arc<Resource>) -> Instance {
    let mut clock = Clock::default();
    clock.control(Control::Play, 0);
    Instance {
        node: 1,
        resource: r,
        rect: Rect {
            x: 0,
            y: 0,
            width: 32,
            height: 32,
        },
        clock,
        generation: 1,
    }
}

#[test]
fn unrelated_scene_publications_do_not_starve_jobs_or_wake_static_vectors() {
    for (source, reduced) in [(SOLID, false), (MOTION, false), (MOTION, true)] {
        let mut a = Atlas::new();
        a.configure(vec![instance(resource(source))], 0, 0xffffffff, reduced)
            .unwrap();
        a.set_visible(true, 0);
        for t in 0..8 {
            // Text/action state may be published faster than raster completion.
            a.configure(a.instances().to_vec(), t, 0xffffffff, reduced)
                .unwrap();
            a.step(t).unwrap();
        }
        assert!(
            a.staging().is_some(),
            "unchanged scenes must not restart the job"
        );
        a.configure(a.instances().to_vec(), 8, 0xffffffff, reduced)
            .unwrap();
        assert!(
            a.publish(8),
            "a pending GPU upload must retain its ready pixels"
        );
        let next = a.next_deadline();
        if source == SOLID || reduced {
            assert_eq!(next, None);
        } else {
            assert!(next.is_some());
        }
        a.configure(a.instances().to_vec(), 9, 0xffffffff, reduced)
            .unwrap();
        assert_eq!(a.next_deadline(), next);
        assert!(!a.publish(9));
        let old = a.pixels().to_vec();
        // A real placement change does restart and retains the old full image.
        let mut moved = a.instances().to_vec();
        moved[0].rect.x = 40;
        a.configure(moved, 10, 0xffffffff, reduced).unwrap();
        a.step(10).unwrap();
        assert_eq!(a.published()[0].rect.x, 0);
        assert!(a.pixels() == old);
        for t in 11..18 {
            a.step(t).unwrap();
        }
        assert!(a.publish(18));
        assert_eq!(a.published()[0].rect.x, 40);
        assert!(a.pixels()[..32 * 4].iter().all(|p| *p == 0));
        a.set_visible(false, 19);
        assert_eq!(a.next_deadline(), None);
        a.configure(a.instances().to_vec(), 20, 0xffffffff, reduced)
            .unwrap();
        assert_eq!(a.next_deadline(), None);
        a.set_visible(true, 1000);
        for t in 1000..1008 {
            a.step(t).unwrap();
        }
        assert!(a.publish(1008));
        a.clear();
        assert_eq!(a.next_deadline(), None);
        assert!(a.pixels().iter().all(|p| *p == 0));
    }
}
