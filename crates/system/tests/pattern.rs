use gen_system::credential::{Method, Pattern};
#[test]
fn coalesced_motion_inserts_crossed_nodes_in_order_and_cannot_repeat_or_skip_a_middle_node() {
    let mut p = Pattern::new();
    p.begin(0, 0);
    p.motion(2048, 0);
    p.motion(2048, 1024);
    p.motion(0, 1024);
    assert_eq!(p.nodes(), [0, 1, 2, 5, 4, 3]);
    p.motion(0, 0);
    assert_eq!(p.nodes(), [0, 1, 2, 5, 4, 3]);
    let secret = p.finish().unwrap();
    assert_eq!(secret.as_bytes(), [0, 1, 2, 5, 4, 3]);
    assert!(!p.active());
    assert!(p.nodes().is_empty());
    assert!(Method::Pattern.validate(secret.as_bytes()).is_ok());
    for invalid in [
        &[0, 2, 5, 4, 3, 6][..],
        &[0, 1, 2, 5, 4, 4],
        &[0, 1, 2, 5, 4, 9],
        &[0, 1, 2, 5, 4],
    ] {
        assert!(Method::Pattern.validate(invalid).is_err());
    }
}
#[test]
fn diagonal_hits_are_bounded_and_cancel_invalid_or_short_gestures_without_returning_a_prefix() {
    let mut p = Pattern::new();
    p.begin(0, 0);
    p.motion(2048, 2048);
    assert_eq!(p.nodes(), [0, 4, 8]);
    assert!(p.finish().is_err());
    assert!(p.nodes().is_empty());
    p.begin(0, 0);
    p.motion(i32::MAX, i32::MIN);
    assert!(!p.active());
    assert!(p.nodes().is_empty());
    p.begin(0, 0);
    p.motion(2048, 0);
    p.clear();
    p.motion(2048, 2048);
    assert!(!p.active());
    assert!(p.finish().is_err());
    assert_eq!(Method::decode(3), Ok(Method::Pattern));
    assert_eq!(Method::decode(1), Ok(Method::Pin));
}
