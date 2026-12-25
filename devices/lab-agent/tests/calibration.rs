use ogen_device_lab_agent::{
    calibration::{Affine, Guide, Point},
    pointer::{Phase, Pointer},
};

fn raw(p: Point) -> Point {
    Point::new(p.y + 100, 1800 - p.x)
}
fn tap(guide: &mut Guide, p: Point, now: u64) {
    guide.feed(&[], now);
    for n in 0..4 {
        guide.feed(&[p], now + 10 + n * 30);
    }
    guide.feed(&[], now + 140);
}
fn calibrated() -> Guide {
    let mut guide = Guide::new(800, 1280).unwrap();
    for index in 0..5 {
        let p = raw(guide.target().unwrap());
        tap(&mut guide, p, index * 200);
    }
    assert!(guide.view().ready);
    guide
}
#[test]
fn five_targets_handle_axis_swap_inversion_and_full_screen_edges() {
    let g = calibrated();
    let m = g.mapping().unwrap();
    for p in [
        Point::new(0, 0),
        Point::new(799, 1279),
        Point::new(400, 640),
    ] {
        assert_eq!(m.map(raw(p), 800, 1280), Some(p));
    }
    assert_eq!(g.residual_sq(), 0);
    assert!(Guide::new(0, 1280).is_none());
    assert!(Guide::new(8193, 1280).is_none());
}
#[test]
fn repeated_short_moving_or_multiple_contacts_do_not_calibrate() {
    let mut g = Guide::new(800, 1280).unwrap();
    let p = Point::new(200, 300);
    g.feed(&[p], 0);
    g.feed(&[p], 100);
    g.feed(&[], 200);
    assert_eq!(g.view().index, 0);
    for t in 0..3 {
        g.feed(&[p], 300 + t);
    }
    g.feed(&[], 304);
    assert_eq!(g.view().index, 0);
    g.feed(&[p], 400);
    g.feed(&[Point::new(400, 300)], 450);
    g.feed(&[], 480);
    assert_eq!(g.view().index, 0);
    g.feed(&[p, p], 500);
    g.feed(&[p], 600);
    g.feed(&[p], 700);
    g.feed(&[], 800);
    assert_eq!(g.view().index, 0);
    tap(&mut g, p, 1000);
    assert_eq!(g.view().index, 1);
}
#[test]
fn independent_validation_rejects_a_bad_fourth_point_and_restarts_the_guide() {
    let mut g = Guide::new(800, 1280).unwrap();
    for index in 0..5 {
        let mut p = raw(g.target().unwrap());
        if index == 3 {
            p.x += 200;
        }
        tap(&mut g, p, index * 200);
    }
    assert!(!g.view().ready);
    assert_eq!((g.view().index, g.view().retries), (0, 1));
    assert!(g.anchor(0).is_none());
    assert!(Affine::fit([Point::new(10, 10); 3], [Point::new(10, 10); 3]).is_none());
}
#[test]
fn pointer_reports_release_at_last_position_and_cancels_instead_of_false_clicks() {
    let g = calibrated();
    let m = g.mapping().unwrap();
    let mut pointer = Pointer::default();
    let a = raw(Point::new(300, 400));
    let b = raw(Point::new(500, 600));
    assert_eq!(pointer.feed(&[a], m, 800, 1280).unwrap().phase, Phase::Down);
    assert!(pointer.feed(&[a], m, 800, 1280).is_none());
    assert_eq!(pointer.feed(&[b], m, 800, 1280).unwrap().phase, Phase::Move);
    let up = pointer.feed(&[], m, 800, 1280).unwrap();
    assert_eq!((up.phase, up.position), (Phase::Up, Point::new(500, 600)));
    pointer.feed(&[a], m, 800, 1280);
    assert_eq!(
        pointer.feed(&[a, b], m, 800, 1280).unwrap().phase,
        Phase::Cancel
    );
    assert!(pointer.feed(&[a], m, 800, 1280).is_none());
    pointer.feed(&[], m, 800, 1280);
    assert_eq!(pointer.feed(&[a], m, 800, 1280).unwrap().phase, Phase::Down);
    assert_eq!(
        pointer
            .feed(&[Point::new(4000, 4000)], m, 800, 1280)
            .unwrap()
            .phase,
        Phase::Cancel
    );
}

#[test]
fn immutable_profiles_recheck_geometry_points_and_validation_before_enabling_input() {
    let guide = calibrated();
    let mut bytes = Vec::from(&b"OGCAL01\0"[..]);
    bytes.extend(800u16.to_le_bytes());
    bytes.extend(1280u16.to_le_bytes());
    for index in 0..5 {
        let (raw, _) = guide.anchor(index).unwrap();
        bytes.extend(raw.x.to_le_bytes());
        bytes.extend(raw.y.to_le_bytes());
    }
    assert!(Guide::from_profile(&bytes, 800, 1280).unwrap().view().ready);
    assert!(Guide::from_profile(&bytes, 1280, 800).is_none());
    assert!(Guide::from_profile(&bytes[..31], 800, 1280).is_none());
    bytes[24..28].fill(0);
    assert!(Guide::from_profile(&bytes, 800, 1280).is_none());
}
