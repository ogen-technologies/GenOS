#![cfg(feature = "compiler")]
use gen_vector::{
    Error,
    animation::{Clock, Control},
    cache::{Cache, Key},
    compiler::compile,
    decode, encode,
    raster::{Options, Scratch, render},
};
fn svg(body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{body}</svg>"#)
}
fn pixels(source: &str, time: u64) -> Vec<u32> {
    let d = compile(source).unwrap();
    let mut p = vec![0; 48 * 48];
    let mut scratch = Box::new(Scratch::default());
    render(
        &d,
        48,
        48,
        &mut p,
        &mut scratch,
        Options {
            time_ms: time,
            ..Options::default()
        },
    )
    .unwrap();
    p
}
#[test]
fn paths_relative_curves_arcs_shapes_and_strokes_round_trip() {
    let d=compile(&svg(r#"<g fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12c0-10 18-10 18 0s-18 10-18 0m3 0q6-6 12 0t-12 0M4 4a5 5 30 0 1 8 2"/><rect x="3" y="3" width="18" height="18" rx="3"/></g>"#)).unwrap();
    let b = encode(&d).unwrap();
    assert_eq!(decode(&b).unwrap(), d);
    assert!(!d.paths().is_empty());
    assert!(d.paths().iter().map(|p| p.edges.len()).sum::<usize>() <= 4096);
}
#[test]
fn opacity_groups_composite_after_overlapping_children() {
    let p = pixels(
        &svg(
            r#"<g opacity=".5" fill="red"><rect width="18" height="24"/><rect x="6" width="18" height="24"/></g>"#,
        ),
        0,
    );
    assert_eq!(p[24 * 48 + 4], p[24 * 48 + 24]);
    assert_eq!(p[24 * 48 + 24] & 255, 128);
}
#[test]
fn evenodd_holes_clip_gradient_and_local_style() {
    let p = pixels(
        &svg(
            r##"<defs><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><clipPath id="c"><circle cx="12" cy="12" r="11"/></clipPath></defs><g clip-path="url(#c)"><path style="fill:url(#g);fill-rule:evenodd" d="M0 0H24V24H0Z M8 8h8v8H8z"/></g>"##,
        ),
        0,
    );
    assert_eq!(p[0], 0);
    assert_eq!(p[24 * 48 + 24], 0);
    assert!(p[24 * 48 + 6] >> 24 > p[24 * 48 + 6] >> 8 & 255);
    assert!(p[24 * 48 + 42] >> 24 < p[24 * 48 + 42] >> 8 & 255);
}
#[test]
fn malformed_xml_external_resources_cycles_and_unknown_effects_fail_closed() {
    for source in [
        svg(r#"<script/>"#),
        svg(r#"<image href="https://example.org/a"/>"#),
        svg(r#"<path d="M0 0h10v10z" filter="blur(2)"/>"#),
        svg(r##"<use href="#a"/><defs><g id="a"><use href="#a"/></g></defs>"##),
        svg(r#"<g style="mix-blend-mode:multiply"/>"#),
        svg(r#"<rect width="1" height="1" onload="evil()"/>"#),
        svg(r#"<svg x="10" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#),
        svg(
            r##"<rect id="r" width="10" height="10"/><animate href="#r" attributeName="opacity" from="0" to="1" dur="1s"/>"##,
        ),
        svg(
            r##"<defs><clipPath id="c"><rect width="10" height="10"><animate attributeName="opacity" from="0" to="1" dur="1s"/></rect></clipPath></defs><rect width="24" height="24" clip-path="url(#c)"/>"##,
        ),
        svg(
            r##"<defs><linearGradient id="g"><stop offset="0"><animate attributeName="stop-color" from="red" to="blue" dur="1s"/></stop></linearGradient></defs>"##,
        ),
        svg(r#"<rect width="24" height="24"><circle cx="12" cy="12" r="8"/></rect>"#),
        svg(r##"<defs id="d"><rect width="10" height="10"/></defs><use href="#d"/>"##),
    ] {
        assert!(compile(&source).is_err(), "{source}");
    }
    assert!(compile(&" ".repeat(gen_vector::SOURCE_LIMIT + 1)).is_err());
}
#[test]
fn animation_and_compatible_morph_change_pixels_and_freeze() {
    let source = svg(
        r#"<path fill="red" d="M2 2h8v8H2z"><animate attributeName="d" dur="1s" fill="freeze" values="M2 2h8v8H2z;M12 12h8v8H12z"/></path>"#,
    );
    let a = pixels(&source, 0);
    let b = pixels(&source, 500);
    let c = pixels(&source, 1000);
    assert_ne!(a, b);
    assert_ne!(b, c);
    assert_eq!(c, pixels(&source, 10000));
    let invalid = svg(
        r#"<path d="M0 0L4 4Z"><animate attributeName="d" dur="1s" values="M0 0L4 4Z;M0 0Q2 2 4 4Z"/></path>"#,
    );
    assert_eq!(compile(&invalid).unwrap_err().error, Error::Topology);
}
#[test]
fn clock_hides_without_polling_and_resumes_from_same_phase() {
    let d=compile(&svg(r#"<rect width="10" height="10"><animate attributeName="opacity" from="0" to="1" dur="1s" repeatCount="indefinite"/></rect>"#)).unwrap();
    let mut c = Clock::default();
    c.set_visible(true, 100);
    c.control(Control::Play, 100);
    assert_eq!(c.time(400), 300);
    c.set_visible(false, 400);
    assert_eq!(c.time(10000), 300);
    assert_eq!(c.next_deadline(&d, 10000, false, 16), None);
    c.set_visible(true, 10000);
    assert_eq!(c.time(10100), 400);
    assert_eq!(c.next_deadline(&d, 10100, true, 16), None);
    c.control(Control::Seek(500), 10100);
    assert_eq!(c.time(10100), 500);
    c.control(Control::Stop, 10100);
    assert_eq!(c.time(20000), 0);
}
#[test]
fn cache_keys_and_revocation_never_reuse_private_pixels() {
    let mut arena = vec![0; 48 * 48 * 2];
    let mut cache = Cache::new(&mut arena).unwrap();
    let d = compile(&svg(r#"<rect width="24" height="24" fill="red"/>"#)).unwrap();
    let mut scratch = Box::new(Scratch::default());
    let key = Key {
        owner: [3; 32],
        asset: 1,
        revision: 1,
        width: 48,
        height: 48,
        scale: 1,
        theme: 0,
        contrast: false,
        profile: 0,
        epoch: 7,
        frame: 0,
    };
    cache
        .prepare(key, &d, &mut scratch, Options::default())
        .unwrap();
    assert!(cache.get(key).is_some());
    assert!(cache.get(Key { epoch: 8, ..key }).is_none());
    cache.invalidate_private(8);
    assert!(cache.get(key).is_none());
    drop(cache);
    assert!(arena.iter().all(|p| *p == 0));
}
#[test]
fn truncated_and_mutated_compiled_resources_do_not_panic() {
    let d = compile(&svg(r#"<rect width="24" height="24" rx="3"/>"#)).unwrap();
    let b = encode(&d).unwrap();
    for len in 0..b.len() {
        assert!(decode(&b[..len]).is_err());
    }
    let mut scratch = Box::new(Scratch::default());
    let mut out = vec![0; 16 * 16];
    for i in (0..b.len()).step_by(3) {
        let mut altered = b.clone();
        altered[i] ^= 0xff;
        if let Ok(d) = decode(&altered) {
            let _ = render(&d, 16, 16, &mut out, &mut scratch, Options::default());
        }
    }
}
#[test]
fn rotation_interpolates_angle_instead_of_collapsing_the_matrix() {
    let body = r#"<rect x="4" y="10" width="16" height="4" fill="red"><animateTransform attributeName="transform" type="rotate" values="0 12 12;180 12 12" dur="1s" fill="freeze"/></rect>"#;
    let rotated = pixels(&svg(body), 500);
    let expected = pixels(
        &svg(
            r#"<rect x="4" y="10" width="16" height="4" fill="red" transform="rotate(90 12 12)"/>"#,
        ),
        0,
    );
    // Half a millisecond maps to a Q16 phase, not an exact real-valued 90°.
    // Q8 edge rounding may change coverage by two alpha levels, never area.
    for (a, b) in rotated.iter().zip(&expected) {
        for shift in [0, 8, 16, 24] {
            assert!(((a >> shift) & 255).abs_diff((b >> shift) & 255) <= 2);
        }
    }
    assert_eq!(
        rotated.iter().filter(|p| **p & 255 > 250).count(),
        expected.iter().filter(|p| **p & 255 > 250).count()
    );
    let d = compile(&svg(body)).unwrap();
    assert_eq!(decode(&encode(&d).unwrap()).unwrap(), d);
}
#[test]
fn inherited_gradient_geometry_and_radial_percentage_radius_are_preserved() {
    let inherited = pixels(
        &svg(
            r##"<defs><linearGradient id="base" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><linearGradient id="g" href="#base"/></defs><rect width="24" height="24" fill="url(#g)"/>"##,
        ),
        0,
    );
    assert!(inherited[4 * 48 + 24] >> 24 > inherited[43 * 48 + 24] >> 24);
    let cycle = svg(
        r##"<defs><linearGradient id="a" href="#b"/><linearGradient id="b" href="#a"/></defs><rect width="24" height="24" fill="url(#a)"/>"##,
    );
    assert!(compile(&cycle).is_err());
    let p = pixels(
        r##"<svg viewBox="10 20 24 24"><defs><radialGradient id="r" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="white"/><stop offset="1" stop-color="black"/></radialGradient></defs><rect x="10" y="20" width="24" height="24" fill="url(#r)"/></svg>"##,
        0,
    );
    assert!((p[24 * 48 + 24] >> 24) > 240);
    assert!((p[24 * 48] >> 24) < 12);
}
#[test]
fn aspect_none_and_alignment_and_indefinite_set_are_explicit() {
    let source = r#"<svg viewBox="0 0 24 12" preserveAspectRatio="none"><rect width="24" height="12" fill="red"/></svg>"#;
    assert!(pixels(source, 0).iter().all(|p| *p == 0xff0000ff));
    let source = r#"<svg viewBox="0 0 24 12" preserveAspectRatio="xMinYMax meet"><rect width="24" height="12" fill="red"/></svg>"#;
    let p = pixels(source, 0);
    assert_eq!(p[0], 0);
    assert_eq!(p[47 * 48], 0xff0000ff);
    let source = svg(
        r#"<rect width="24" height="24" fill="red"><set attributeName="fill" to="blue" begin="1s"/></rect>"#,
    );
    assert_eq!(pixels(&source, 0)[0], 0xff0000ff);
    assert_eq!(pixels(&source, 1000)[0], 0x0000ffff);
    assert_eq!(pixels(&source, 100_000)[0], 0x0000ffff);
    assert!(compile(&svg(r#"<polygon points="0,0 20,0 20,20 broken"/>"#)).is_err());
}
#[test]
fn atlas_never_publishes_partial_pixels_or_mismatched_placement_and_wipes() {
    use gen_vector::{
        atlas::{Atlas, Instance, Rect},
        resource::Resource,
    };
    let bytes =
        encode(&compile(&svg(r#"<rect width="24" height="24" fill="red"/>"#)).unwrap()).unwrap();
    let r = Resource::load(&bytes).unwrap();
    let mut a = Atlas::new();
    a.configure(
        vec![Instance {
            node: 1,
            resource: r.clone(),
            rect: Rect {
                x: 0,
                y: 0,
                width: 24,
                height: 24,
            },
            clock: Clock::default(),
            generation: 0,
        }],
        0,
        0xffffffff,
        false,
    )
    .unwrap();
    a.set_visible(true, 0);
    a.step(0).unwrap();
    assert!(a.staging().is_none());
    assert!(a.pixels().iter().all(|v| *v == 0));
    for t in 1..10 {
        a.step(t).unwrap();
    }
    assert!(a.staging().is_some());
    assert!(a.published().is_empty());
    assert!(a.publish(10));
    assert_eq!(a.published()[0].rect.x, 0);
    let previous = a.pixels().to_vec();
    a.configure(
        vec![Instance {
            node: 1,
            resource: r,
            rect: Rect {
                x: 32,
                y: 0,
                width: 24,
                height: 24,
            },
            clock: Clock::default(),
            generation: 0,
        }],
        11,
        0xffffffff,
        false,
    )
    .unwrap();
    a.step(11).unwrap();
    assert_eq!(a.pixels(), previous);
    assert_eq!(a.published()[0].rect.x, 0);
    a.set_visible(false, 12);
    assert!(a.next_deadline().is_none());
    a.clear();
    assert!(a.pixels().iter().all(|v| *v == 0));
    assert!(a.published().is_empty());
}

#[test]
fn morph_retains_base_before_begin_and_refuses_ambiguous_arc_interpolation() {
    let base = r#"<path fill="red" d="M1 1h6v6H1z"/>"#;
    let animated = r#"<path fill="red" d="M1 1h6v6H1z"><animate attributeName="d" begin="1s" dur="1s" values="M8 8h6v6H8z;M16 16h6v6H16z"/></path>"#;
    assert_eq!(pixels(&svg(base), 0), pixels(&svg(animated), 999));
    assert_ne!(pixels(&svg(base), 0), pixels(&svg(animated), 1000));
    assert_eq!(compile(&svg(r#"<path d="M1 1A5 5 0 0 0 8 8"><animate attributeName="d" dur="1s" values="M1 1A5 5 0 0 0 8 8;M1 1A9 9 0 0 0 8 8"/></path>"#)).unwrap_err().error, Error::Unsupported);
    assert!(compile(&svg(r#"<g><animateTransform attributeName="transform" type="rotate" values="0;90" dur="1s"/><animateTransform attributeName="transform" type="translate" values="0;10" dur="1s"/><rect width="2" height="2"/></g>"#)).is_err());
}

#[test]
fn inherited_dash_offset_and_default_stop_offset_are_not_lost() {
    let inherited = svg(
        r#"<g fill="none" stroke="white" stroke-width="2" stroke-dasharray="4 2"><path stroke-dashoffset="3" d="M2 12H22"/></g>"#,
    );
    let explicit = svg(
        r#"<path fill="none" stroke="white" stroke-width="2" stroke-dasharray="4 2" stroke-dashoffset="3" d="M2 12H22"/>"#,
    );
    assert_eq!(pixels(&inherited, 0), pixels(&explicit, 0));
    let gradient = svg(
        r##"<defs><linearGradient id="g"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect width="24" height="24" fill="url(#g)"/>"##,
    );
    assert_eq!(
        pixels(&gradient, 0),
        pixels(
            &gradient.replace("<stop stop-color", "<stop offset=\"0\" stop-color"),
            0
        )
    );
}

#[test]
fn dashed_strokes_have_real_gaps_and_reject_unbounded_expansion() {
    let source = svg(
        r#"<path fill="none" stroke="white" stroke-width="2" stroke-dasharray="4 2" d="M2 12H22"/>"#,
    );
    let p = pixels(&source, 0);
    assert_eq!(p[24 * 48 + 6], 0xffffffff);
    assert_eq!(p[24 * 48 + 13], 0);
    assert_eq!(p[24 * 48 + 19], 0xffffffff);
    assert_eq!(
        pixels(
            &source.replace("stroke-dasharray=\"4 2\"", "stroke-dasharray=\"0 0\""),
            0
        ),
        pixels(
            &source.replace("stroke-dasharray=\"4 2\"", "stroke-dasharray=\"none\""),
            0
        )
    );
    assert_eq!(
        compile(&source.replace(
            "stroke-dasharray=\"4 2\"",
            "stroke-dasharray=\"0.0000001 0.0000001\""
        ))
        .unwrap_err()
        .error,
        Error::Capacity
    );
}

#[test]
fn delayed_publication_still_reaches_the_terminal_sample_then_sleeps() {
    use gen_vector::{
        atlas::{Atlas, Instance, Rect},
        resource::Resource,
    };
    let d = compile(&svg(r#"<rect width="24" height="24" fill="red"><animate attributeName="opacity" from="0" to="1" dur="5ms" fill="freeze"/></rect>"#)).unwrap();
    let r = Resource::load(&encode(&d).unwrap()).unwrap();
    let mut clock = Clock::default();
    clock.control(Control::Play, 0);
    let mut atlas = Atlas::new();
    atlas
        .configure(
            vec![Instance {
                node: 1,
                resource: r,
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 24,
                    height: 24,
                },
                clock,
                generation: 1,
            }],
            0,
            0xffffffff,
            false,
        )
        .unwrap();
    atlas.set_visible(true, 0);
    for t in 0..6 {
        atlas.step(t).unwrap();
    }
    assert!(atlas.publish(20));
    assert_eq!(atlas.next_deadline(), Some(20));
    for t in 20..26 {
        atlas.step(t).unwrap();
    }
    assert!(atlas.publish(26));
    assert_eq!(&atlas.pixels()[..4], &[255, 0, 0, 255]);
    assert_eq!(atlas.next_deadline(), None);
    atlas.invalidate_pixels(30);
    assert!(atlas.published().is_empty());
    assert!(atlas.pixels().iter().all(|p| *p == 0));
    for t in 30..36 {
        atlas.step(t).unwrap();
    }
    assert!(atlas.publish(36));
    assert_eq!(&atlas.pixels()[..4], &[255, 0, 0, 255]);
    let constant = compile(&svg(
        r#"<rect width="24" height="24"><set attributeName="fill" to="red" begin="1s"/></rect>"#,
    ))
    .unwrap();
    assert_eq!(constant.tracks()[0].next_deadline(0, false, 16), Some(1000));
    assert_eq!(constant.tracks()[0].next_deadline(1000, false, 16), None);
}
