use gen_system::battery::{Curve, Estimator, Point};
#[test]
fn bounded_monotonic_curve_interpolates_and_filter_rejects_noise() {
    let points = [
        Point {
            millivolts: 4200,
            percent: 100,
        },
        Point {
            millivolts: 3400,
            percent: 0,
        },
    ];
    let curve = Curve::new(&points).unwrap();
    assert_eq!(curve.percent(3800), 50);
    assert_eq!(curve.percent(4600), 100);
    assert_eq!(curve.percent(2500), 0);
    let mut estimator = Estimator::new();
    assert_eq!(estimator.observe(&curve, 3800, Some(false)), Some(50));
    for mv in [3808, 3792, 3808, 3792] {
        assert_eq!(estimator.observe(&curve, mv, Some(false)), Some(50));
    }
    assert_eq!(estimator.observe(&curve, 4200, Some(true)), Some(100));
    assert_eq!(estimator.observe(&curve, 0, None), None);
    assert!(Curve::new(&[]).is_none());
    assert!(Curve::new(&[points[1], points[0]]).is_none());
}
