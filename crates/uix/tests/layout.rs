use gen_app_contract::scene::AppScene;
use gen_uix::{
    Bounds as B, TextStyle, View,
    layout::{Column, Grid, Row},
};
#[test]
fn bounded_layout_is_exact_and_exhaustion_does_not_consume_space() {
    let mut row = Row::new(B::new(24, 10, 100, 40), 8);
    assert_eq!(row.take(44), Some(B::new(24, 10, 44, 40)));
    assert_eq!(row.take(49), None);
    assert_eq!(row.take(48), Some(B::new(76, 10, 48, 40)));
    assert_eq!(row.take(1), None);
    let mut column = Column::new(B::new(10, 20, 40, 100).bottom(), 4);
    assert_eq!(column.take(40), Some(B::new(10, 20, 40, 40).bottom()));
    assert_eq!(column.take(56), Some(B::new(10, 64, 40, 56).bottom()));
    let grid = Grid::new(B::new(96, 176, 288, 324).bottom(), [72, 72], [36, 12], 3);
    for i in 0..12 {
        assert_eq!(
            grid.cell(i),
            Some(B::new(96 + i % 3 * 108, 176 + i / 3 * 84, 72, 72).bottom())
        );
    }
    assert_eq!(grid.cell(12), None);
    assert_eq!(
        Grid::new(B::new(0, 0, 65535, 65535), [65535; 2], [65535; 2], 1).cell(65535),
        None
    );
    assert_eq!(
        Grid::new(B::new(0, 0, 65535, 65535), [65535; 2], [2; 2], 1).cell(65535),
        None,
        "a valid stride product can still overflow at the cell edge"
    );
    assert_eq!(
        Grid::new(B::new(65530, 65530, 10, 10), [10; 2], [0; 2], 1).cell(0),
        None
    );
    assert_eq!(
        Grid::new(B::new(0, 0, 10, 10), [1; 2], [0; 2], 0).cell(0),
        None
    );
}
#[test]
fn optional_nodes_do_not_change_explicit_identity_and_duplicates_are_rejected() {
    for optional in [false, true] {
        let mut scene = AppScene::default();
        let mut v = View::new(&mut scene, "Test");
        if optional {
            v.text_id(10, B::new(0, 0, 100, 24), "Optional", TextStyle::Body);
        }
        v.text_id(20, B::new(0, 24, 100, 24), "Stable", TextStyle::Body);
        v.finish().unwrap();
        assert_eq!(scene.nodes[usize::from(optional)].unwrap().id, 20);
        let mut v = View::new(&mut scene, "Test");
        for _ in 0..2 {
            v.text_id(20, B::new(0, 0, 100, 24), "Duplicate", TextStyle::Body);
        }
        assert!(v.finish().is_err());
        assert_eq!(scene, AppScene::default());
    }
}
