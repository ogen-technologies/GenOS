use gen_app_contract::{APP_CAPACITY, AppId};
use gen_ui::{
    Rect,
    launcher_space::LauncherLayout,
    open_tasks::{HOME_CAPACITY, Layout, Projection},
};

#[test]
fn bottom_glyphs_converge_toward_the_close_mark_before_fading_away() {
    for hand in gen_desktop::Handedness::ALL {
        let l = LauncherLayout::new(1024, 0).with_handedness(hand);
        let center = l.communication.x + l.communication.w / 2;
        for index in 0..3 {
            let mut previous = i32::MAX;
            for progress in 0..=1024 {
                let glyph = l.communication_icon(index, progress);
                let distance = (glyph.x + glyph.w / 2 - center).abs();
                assert!(distance <= previous);
                assert_eq!(glyph.intersection(l.communication), glyph);
                assert_eq!((glyph.w, glyph.h), (24, 24));
                if progress >= 768 {
                    assert_eq!(distance, 0);
                }
                previous = distance;
            }
        }
    }
}

fn geometry(position: i32, count: usize, scroll: i32) -> Layout {
    let launcher = LauncherLayout::new(position, 0);
    Layout::new(
        launcher.open_tasks_home,
        launcher.open_tasks_rail,
        launcher.progress,
        count,
        scroll,
    )
    .with_reversed_rail(position > 1024)
}

#[test]
fn home_glass_keeps_its_height_while_its_icons_migrate_into_either_rail() {
    for hand in gen_desktop::Handedness::ALL {
        for count in 1..=APP_CAPACITY {
            let home = geometry(1024, count, 0).with_handedness(hand);
            for direction in [-1, 1] {
                for progress in 0..=1024 {
                    let layout =
                        geometry(1024 + direction * progress, count, 0).with_handedness(hand);
                    let plate = layout.surface_bounds();
                    assert_eq!(plate.h, home.surface_bounds().h);
                    assert_eq!((plate.x, plate.w), (layout.viewport.x, layout.viewport.w));
                    assert_eq!(plate.y + plate.h, layout.viewport.y + layout.viewport.h);
                    assert!(plate.h == 80 || plate.h == 152);
                    if progress >= 256 {
                        assert_eq!(layout.surface_alpha(), 0);
                    }
                }
            }
        }
    }
    // Dismissal at Home still follows the retained, animated reflow size.
    let mut closing = geometry(1024, 1, 0);
    closing.viewport.h = 120;
    assert_eq!(closing.surface_bounds(), closing.viewport);
}
#[test]
fn home_surface_disappears_by_a_quarter_of_the_swipe_without_changing_icon_poses() {
    for hand in gen_desktop::Handedness::ALL {
        for direction in [-1, 1] {
            let mut previous = 255;
            for progress in 0..=1024 {
                let layout = geometry(1024 + direction * progress, 6, 0).with_handedness(hand);
                let before = layout.item(AppId::Notes, 0);
                let alpha = layout.surface_alpha();
                assert!(alpha <= previous);
                assert_eq!(layout.item(AppId::Notes, 0), before);
                assert_eq!(
                    alpha,
                    geometry(1024 + direction * progress, 6, 0).surface_alpha()
                );
                if progress == 0 {
                    assert_eq!(alpha, 255);
                }
                if progress >= 256 {
                    assert_eq!(alpha, 0);
                }
                previous = alpha;
            }
        }
    }
}
#[test]
fn home_strip_precedes_communication_and_both_rails_keep_live_identities() {
    let entries: [Option<AppId>; APP_CAPACITY] =
        core::array::from_fn(|i| Some(AppId([i as u8; 32])));
    let home = geometry(1024, entries.len(), 0);
    let first: Vec<_> = Projection::new(&entries, home)
        .filter(|p| p.target.intersection(home.viewport) == p.target)
        .collect();
    assert_eq!(first.len(), HOME_CAPACITY);
    assert!(first.chunks(HOME_CAPACITY / 2).all(|row| {
        row.windows(2)
            .all(|p| p[0].target.y == p[1].target.y && p[0].target.x < p[1].target.x)
    }));
    let communication = LauncherLayout::new(1024, 0).communication;
    assert_eq!(home.viewport.y + home.viewport.h + 16, communication.y);
    for position in [0, 2048] {
        let rail = geometry(position, entries.len(), 0);
        let projected: Vec<_> = Projection::new(&entries, rail).collect();
        assert!(projected.windows(2).all(|p| p[0].target.x == p[1].target.x
            && if position > 1024 {
                p[0].target.y > p[1].target.y
            } else {
                p[0].target.y < p[1].target.y
            }));
        for (index, p) in projected.iter().enumerate() {
            let source = if position > 1024 {
                entries.len() - projected.len() + index
            } else {
                index
            };
            assert_eq!(p.app, entries[source].unwrap());
            assert_eq!(p.icon.w, p.icon.h);
            assert!(p.icon.w >= 48);
            assert_eq!(p.target.w, 48);
        }
    }
}

#[test]
fn compact_home_grows_by_content_to_two_rows_without_crossing_search_or_communication() {
    let launcher = LauncherLayout::new(1024, 0);
    for count in 1..=APP_CAPACITY {
        let l = geometry(1024, count, 0);
        assert_eq!(l.viewport.x * 2 + l.viewport.w, gen_ui::WIDTH as i32);
        assert!(l.viewport.w <= launcher.open_tasks_home.w);
        assert!(l.viewport.y > launcher.search.y + launcher.search.h + 24);
        assert_eq!(l.viewport.y + l.viewport.h + 16, launcher.communication.y);
        assert_eq!(l.viewport.h, if count <= 6 { 80 } else { 152 });
        if count >= 6 {
            assert!(l.viewport.w >= gen_ui::WIDTH as i32 - 32);
        }
        if count == 1 {
            assert_eq!(l.viewport.w, 88);
        }
        if count <= HOME_CAPACITY {
            assert_eq!(l.max_scroll(), 0);
        }
    }
}

#[test]
fn six_apps_fill_one_home_row_before_a_second_row_is_needed() {
    for hand in gen_desktop::Handedness::ALL {
        for count in 4..=HOME_CAPACITY {
            let layout = geometry(1024, count, 0).with_handedness(hand);
            let first = layout.item(AppId([0; 32]), 0);
            for index in 0..count {
                let p = layout.item(AppId([index as u8; 32]), index);
                assert_eq!(p.target.y, first.target.y + if index < 6 { 0 } else { 72 });
                assert_eq!(p.target.intersection(layout.viewport), p.target);
                assert!(layout.hit(p, p.icon.x + 26, p.icon.y + 26));
            }
            assert_eq!(layout.max_scroll(), 0);
        }
    }
}

#[test]
fn home_column_count_adapts_to_available_width_and_clipped_neighbors_stay_bounded() {
    for (width, columns) in [(232, 3), (304, 4), (376, 5), (448, 6)] {
        let home = Rect::new(16, 500, width, 80);
        let rail = Rect::new(8, 284, 48, 200);
        let single = Layout::new(home, rail, 0, columns, 0);
        assert_eq!(single.viewport.h, 80);
        assert_eq!(single.viewport.w, width);
        let double = Layout::new(home, rail, 0, columns + 1, 0);
        assert_eq!(double.viewport.h, 152);
        assert_eq!(double.viewport.w, width);
    }
    let entries: [Option<AppId>; APP_CAPACITY] =
        core::array::from_fn(|i| Some(AppId([i as u8; 32])));
    for hand in gen_desktop::Handedness::ALL {
        for offset in 0..72 {
            let layout = geometry(1024, APP_CAPACITY, offset).with_handedness(hand);
            assert!(Projection::new(&entries, layout).count() <= HOME_CAPACITY + 4);
        }
    }
}
#[test]
fn all_strip_sizes_keep_distinct_targets_centered_or_reachable_in_both_hands() {
    for hand in gen_desktop::Handedness::ALL {
        for count in 1..=APP_CAPACITY {
            let home = geometry(1024, count, 0).with_handedness(hand);
            for scroll in [0, home.max_scroll() / 2, home.max_scroll()] {
                let mut l = home;
                l.scroll = scroll;
                for i in 0..count {
                    let a = l.item(AppId([i as u8; 32]), i);
                    for j in i + 1..count {
                        let b = l.item(AppId([j as u8; 32]), j);
                        let overlap = a.target.intersection(b.target);
                        assert!(overlap.w == 0 || overlap.h == 0);
                    }
                }
                let index = if scroll == 0 {
                    0
                } else if scroll == home.max_scroll() {
                    count - 1
                } else {
                    continue;
                };
                let p = l.item(AppId([index as u8; 32]), index);
                assert_eq!(p.target.intersection(l.viewport), p.target);
                assert!(l.hit(p, p.icon.x + 26, p.icon.y + 26));
            }
        }
    }
}
#[test]
fn every_morph_step_preserves_square_icons_and_the_common_hit_geometry() {
    for target in [0, 2048] {
        for step in 0..=64 {
            let position = 1024 + (target - 1024) * step / 64;
            let layout = geometry(position, 4, 0);
            for index in 0..4 {
                let placement = layout.item(AppId([index as u8; 32]), index);
                assert_eq!(placement.icon.w, placement.icon.h);
                assert!((48..=56).contains(&placement.icon.w));
                let visible = placement.target.intersection(layout.viewport);
                if visible.w >= 48 && visible.h >= 48 {
                    assert!(layout.hit(
                        placement,
                        visible.x + visible.w / 2,
                        visible.y + visible.h / 2
                    ));
                }
                assert!(!layout.hit(placement, layout.viewport.x - 1, placement.target.y));
            }
        }
    }
}
#[test]
fn scrolling_is_bounded_and_reaches_the_last_of_all_sixty_four_tasks() {
    let entries = core::array::from_fn::<_, APP_CAPACITY, _>(|i| Some(AppId([i as u8; 32])));
    for position in [0, 1024, 2048] {
        let start = geometry(position, APP_CAPACITY, i32::MIN);
        assert_eq!(start.scroll, 0);
        let end = geometry(position, APP_CAPACITY, i32::MAX);
        assert_eq!(end.scroll, end.max_scroll());
        let last = Projection::new(&entries, end)
            .max_by_key(|p| {
                if position == 1024 {
                    p.target.x
                } else {
                    p.target.y
                }
            })
            .expect("last live task is reachable");
        assert_eq!(
            last.app,
            entries[if position > 1024 { 0 } else { APP_CAPACITY - 1 }].unwrap()
        );
        let visible = last.target.intersection(end.viewport);
        assert!(visible.w >= 48 && visible.h >= 48);
        assert!(end.hit(last, visible.x + visible.w / 2, visible.y + visible.h / 2));
        assert_eq!(geometry(position, 0, i32::MAX).scroll, 0);
    }
}
#[test]
fn clipping_prevents_partial_targets_from_receiving_invisible_taps() {
    let layout = Layout::new(
        Rect::new(40, 400, 400, 200),
        Rect::new(8, 280, 48, 200),
        1024,
        8,
        40,
    );
    let first = layout.item(AppId::Notes, 0);
    assert_eq!(first.target.intersection(layout.viewport).h, 24);
    assert!(!layout.hit(first, 32, 284));
    let second = layout.item(AppId::Phone, 1);
    assert!(layout.hit(second, second.target.x + 24, second.target.y + 24));
}

#[test]
fn short_rails_anchor_tasks_at_the_bottom_below_search_and_above_communication() {
    for position in [0, 2048] {
        let launcher = LauncherLayout::new(position, 0);
        for count in 1..=4 {
            let l = geometry(position, count, 0);
            let last = l.item(AppId([1; 32]), if position > 1024 { 0 } else { count - 1 });
            assert_eq!(last.target.y + last.target.h, l.viewport.y + l.viewport.h);
            assert!(last.target.y + last.target.h <= launcher.communication.y);
            assert!(launcher.search.y + launcher.search.h <= l.viewport.y);
            assert_eq!(l.max_scroll(), 0);
        }
    }
}

#[test]
fn video_order_keeps_camera_first_only_in_the_applications_rail() {
    use gen_desktop::Handedness;
    use gen_ui::launcher_space::LauncherSpace;
    let apps = [AppId::Atlas, AppId::Notes, AppId::Contacts, AppId::Camera];
    let entries = apps.map(Some);
    for hand in Handedness::ALL {
        for position in [0, 1024, 2048] {
            let launcher = LauncherLayout::new(position, 0).with_handedness(hand);
            let layout = Layout::new(
                launcher.open_tasks_home,
                launcher.open_tasks_rail,
                launcher.progress,
                4,
                0,
            )
            .with_handedness(hand)
            .with_reversed_rail(launcher.space == LauncherSpace::Applications);
            let mut projected: Vec<_> = Projection::new(&entries, layout).collect();
            projected.sort_unstable_by_key(|p| {
                if position == 1024 {
                    hand.direction(p.target.x)
                } else {
                    p.target.y
                }
            });
            let displayed: Vec<_> = projected.into_iter().map(|p| p.app).collect();
            let expected = if position == 2048 {
                [AppId::Camera, AppId::Contacts, AppId::Notes, AppId::Atlas]
            } else {
                apps
            };
            assert_eq!(displayed, expected, "{hand:?} in {position}");
        }
    }
    assert_eq!(
        entries,
        apps.map(Some),
        "presentation never rewrites task order"
    );
}
