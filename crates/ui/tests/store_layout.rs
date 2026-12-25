use gen_desktop::Handedness;
use gen_ui::{Rect, layout::store::StoreLayout};
fn inside(outer: Rect, inner: Rect) -> bool {
    inner.w > 0
        && inner.h > 0
        && inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.w <= outer.x + outer.w
        && inner.y + inner.h <= outer.y + outer.h
}
#[test]
fn store_pagination_review_and_preferred_back_fit_every_admitted_canvas() {
    for (w, h) in [(480, 800), (800, 600), (1280, 800), (1600, 1000)] {
        for hand in [Handedness::Left, Handedness::Right] {
            let l = StoreLayout::new(w, h, hand);
            let canvas = Rect::new(0, 0, w, h);
            for r in [
                l.panel,
                l.close,
                l.refresh,
                l.title,
                l.previous,
                l.next,
                l.approve,
                l.install,
                l.confirm_remove(),
                l.permissions.viewport,
            ] {
                assert!(inside(canvas, r), "{w}x{h}: {r:?}");
            }
            assert!((1..=7).contains(&l.rows));
            for i in 0..l.rows {
                assert!(inside(l.panel, l.row(i)));
                assert!(l.row(i).y + l.row(i).h <= l.previous.y);
            }
            if hand == Handedness::Right {
                assert!(l.close.x > l.refresh.x);
            } else {
                assert!(l.close.x < l.refresh.x);
            }
            let count = 22usize.div_ceil(l.permission_columns);
            let max = l.permissions.max(count);
            let bottom = l.permissions.row(count - 1, max).y + l.permissions.row_height;
            let edge = l.permissions.viewport.y + l.permissions.viewport.h;
            if max > 0 {
                assert_eq!(bottom, edge);
            } else {
                assert!(bottom <= edge);
            }
            let ids = (0..24usize.div_ceil(l.rows))
                .flat_map(|page| (0..l.rows).map(move |row| page * l.rows + row))
                .take(24)
                .collect::<Vec<_>>();
            assert_eq!(ids, (0..24).collect::<Vec<_>>());
        }
    }
}
