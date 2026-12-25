//! Shared public geometry for the header and its downward Controls morph.
use crate::{Font, HEIGHT, Rect, WIDTH, launcher_space, layout};
use gen_desktop::controls::{Arrangement, Destination, GRID_CAPACITY};
use gen_desktop::{Handedness, catalog::Control};

const EMPTY: Rect = Rect::new(0, 0, 0, 0);
pub const HEADER_CLOCK_SCALE: u16 = 180;

/// Open vertical lanes before spreading the header horizontally. Both axes
/// follow the same reversible gesture, without a pause or a second animation.
fn header_spread(progress: i32) -> i32 {
    let p = progress.clamp(0, 1024);
    launcher_space::reveal(p * p / 1024, 0, 1024)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeaderLayout {
    pub logo: Rect,
    pub clock: Rect,
    pub battery: Rect,
    pub battery_value: Rect,
    pub width: i32,
    pub handedness: Handedness,
}
impl HeaderLayout {
    pub fn new(width: i32, handedness: Handedness) -> Self {
        if layout::desktop::ENABLED && width >= 800 {
            return Self {
                logo: Rect::new(16, 12, 24, 24),
                clock: Rect::new(width / 2 - 76, 14, 88, 20),
                battery: Rect::new(56, 19, 20, 10),
                battery_value: Rect::new(86, 16, 48, 17),
                width,
                handedness,
            };
        }
        let project = |r: Rect| Rect::new(handedness.x(r.x, r.w, width), r.y, r.w, r.h);
        Self {
            logo: project(Rect::new(16, 16, 28, 28)),
            clock: project(Rect::new(56, 20, 64, 20)),
            battery: project(Rect::new(132, 24, 23, 12)),
            battery_value: project(Rect::new(166, 21, 48, 17)),
            width,
            handedness,
        }
    }
    pub fn project(self, r: Rect) -> Rect {
        if layout::desktop::ENABLED && self.width >= 800 {
            r
        } else {
            Rect::new(self.handedness.x(r.x, r.w, self.width), r.y, r.w, r.h)
        }
    }
    /// The lock cover has its own large clock: leave no phantom clock column.
    pub fn without_clock(mut self) -> Self {
        self.clock = EMPTY;
        if !layout::desktop::ENABLED {
            self.battery = self.project(Rect::new(56, 24, 23, 12));
            self.battery_value = self.project(Rect::new(90, 21, 48, 17));
        }
        self
    }
    pub fn slot(self, index: usize) -> Rect {
        if index >= 5 {
            return EMPTY;
        }
        if layout::desktop::ENABLED {
            return Rect::new(self.width - 196 + index as i32 * 36, 6, 36, 36);
        }
        self.project(Rect::new(self.width - 236 + index as i32 * 44, 8, 44, 44))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControlsLayout {
    pub header: HeaderLayout,
    pub logo: Rect,
    pub clock: Rect,
    pub clock_scale: u16,
    pub battery: Rect,
    pub date: Rect,
    pub battery_value: Rect,
    pub favorites: Rect,
    pub grid_viewport: Rect,
    pub columns: usize,
    pub row_height: i32,
    pub label_font: Font,
    pub lock: Rect,
    pub power: Rect,
    pub notice: Rect,
    pub brightness: Rect,
    pub privacy: Rect,
    pub progress: i32,
    scroll: i32,
}

/// Compatibility geometry for callers without a live UI. New callers use
/// `UiState::controls_layout` so handedness, scroll and identities are retained.
pub fn grid(index: usize) -> Rect {
    ControlsLayout::new(launcher_space::LauncherLayout::new(1024, 0), 1024).pool(index)
}

impl ControlsLayout {
    pub fn new(source: launcher_space::LauncherLayout, progress: i32) -> Self {
        Self::for_height(source, progress, HEIGHT as i32)
    }
    pub fn for_height(_source: launcher_space::LauncherLayout, progress: i32, height: i32) -> Self {
        Self::for_viewport(
            HeaderLayout::new(WIDTH as i32, Handedness::Right),
            progress,
            height,
            Font::Small,
            78,
            0,
        )
    }
    pub fn for_viewport(
        header: HeaderLayout,
        progress: i32,
        height: i32,
        label_font: Font,
        min_label_width: i32,
        scroll: i32,
    ) -> Self {
        let p = progress.clamp(0, 1024);
        if layout::desktop::ENABLED && header.width >= 800 {
            let r = layout::desktop::overview_controls();
            let brightness_y = r.y + r.h - 128;
            let actions_y = brightness_y - 56;
            let grid_y = r.y + 112;
            let grid_height = (actions_y - grid_y - 44).max(0);
            let row_min = 64 + label_font.height() * 2;
            let rows = (grid_height / row_min).clamp(1, GRID_CAPACITY.div_ceil(4) as i32);
            return Self {
                header,
                logo: header.logo,
                clock: header.clock,
                clock_scale: HEADER_CLOCK_SCALE,
                battery: header.battery,
                battery_value: header.battery_value,
                date: EMPTY,
                favorites: Rect::new(r.x, r.y, r.w, 100),
                grid_viewport: Rect::new(r.x, grid_y, r.w, grid_height),
                columns: 4,
                row_height: (grid_height / rows).max(row_min),
                label_font,
                lock: Rect::new(r.x + 12, actions_y, 44, 44),
                power: Rect::new(r.x + r.w - 56, actions_y, 44, 44),
                notice: Rect::new(r.x, actions_y - 36, r.w, 28),
                brightness: Rect::new(r.x, brightness_y, r.w, 48),
                privacy: Rect::new(r.x, r.y + r.h - 68, r.w, 68),
                progress: p,
                scroll,
            };
        }
        let desktop = layout::desktop::ENABLED && header.width >= 800;
        let spread = header_spread(p);
        let descent = launcher_space::reveal(p, 0, 896);
        let centered = |y, w, h| Rect::new((header.width - w) / 2, y, w, h);
        let clock_y = if desktop { 88 } else { 104 };
        let mut clock = launcher_space::morph(header.clock, centered(clock_y, 288, 48), spread);
        clock.y = launcher_space::mix(header.clock.y, clock_y, descent);
        let useful = if desktop {
            (header.width - 80).min(720)
        } else {
            (header.width - 20).max(1)
        };
        let left = (header.width - useful) / 2;
        let battery_target = if desktop {
            Rect::new(left + useful - 212, 108, 144, 24)
        } else {
            centered(190, 168, 28)
        };
        let mut battery = launcher_space::morph(header.battery, battery_target, spread);
        battery.y = launcher_space::mix(header.battery.y, battery_target.y, descent);
        let brightness_y = height.saturating_sub(152);
        let grid_y = if desktop { 292 } else { 348 };
        let grid_height = (brightness_y - 12 - grid_y).max(0);
        let min_pitch = (min_label_width + 14).max(44 + 16);
        let columns = if useful / 5 >= min_pitch { 5 } else { 4 };
        let min_row = 64 + label_font.height() * 2;
        let rows = (grid_height / min_row).clamp(1, GRID_CAPACITY.div_ceil(columns) as i32);
        let row_height = (grid_height / rows).max(min_row);
        let original_bar = header.project(Rect::new(header.width - 236, 8, 220, 44));
        let tools_lift = 28 * (1024 - launcher_space::reveal(p, 384, 1024)) / 1024;
        Self {
            header,
            logo: launcher_space::morph(
                header.logo,
                if desktop {
                    Rect::new(left + 100, 96, 48, 48)
                } else {
                    centered(24, 64, 64)
                },
                spread,
            ),
            clock,
            clock_scale: launcher_space::mix(i32::from(HEADER_CLOCK_SCALE), 512, spread) as u16,
            battery,
            date: if desktop {
                centered(clock.y + clock.h + 2, 288, 18)
            } else {
                centered((clock.y + clock.h + battery.y - 22) / 2, 288, 18)
            },
            battery_value: if p <= 256 {
                header.battery_value
            } else {
                battery
            },
            favorites: Rect::new(
                launcher_space::mix(original_bar.x, left, spread),
                launcher_space::mix(original_bar.y, if desktop { 184 } else { 232 }, descent),
                launcher_space::mix(original_bar.w, useful, spread),
                launcher_space::mix(original_bar.h, 100, spread),
            ),
            grid_viewport: Rect::new(left, grid_y, useful, grid_height),
            columns,
            row_height,
            label_font,
            lock: header.project(if desktop {
                Rect::new(left + 12, 96, 48, 48)
            } else {
                Rect::new(header.width / 2 - 120, 32, 48, 48)
            }),
            power: header.project(if desktop {
                Rect::new(left + useful - 60, 96, 48, 48)
            } else {
                Rect::new(header.width / 2 + 72, 32, 48, 48)
            }),
            notice: Rect::new(
                if desktop { left } else { 24 },
                brightness_y - 40,
                if desktop { useful } else { header.width - 48 },
                28,
            ),
            brightness: Rect::new(
                if desktop { left } else { 24 },
                brightness_y + tools_lift,
                if desktop { useful } else { header.width - 48 },
                48,
            ),
            privacy: Rect::new(
                if desktop { left } else { 24 },
                height.saturating_sub(92) + tools_lift,
                if desktop { useful } else { header.width - 48 },
                68,
            ),
            progress: p,
            scroll,
        }
    }
    pub fn favorite_slot(&self, index: usize) -> Rect {
        if index >= 5 {
            return EMPTY;
        }
        if layout::desktop::ENABLED && self.header.width >= 800 {
            let pitch = self.favorites.w / 5;
            return launcher_space::morph(
                self.header.slot(index),
                Rect::new(
                    self.favorites.x + index as i32 * pitch + (pitch - 56) / 2,
                    self.favorites.y + 4,
                    56,
                    56,
                ),
                self.progress,
            );
        }
        let source = self.header.slot(index);
        let pitch = self.grid_viewport.w / 5;
        let target = self.header.project(Rect::new(
            self.grid_viewport.x + index as i32 * pitch + (pitch - 56) / 2,
            if layout::desktop::ENABLED && self.header.width >= 800 {
                188
            } else {
                236
            },
            56,
            56,
        ));
        let mut slot = launcher_space::morph(source, target, header_spread(self.progress));
        slot.y = launcher_space::mix(
            source.y,
            target.y,
            launcher_space::reveal(self.progress, 0, 896),
        );
        slot
    }
    pub fn pool(&self, index: usize) -> Rect {
        if index >= GRID_CAPACITY {
            return EMPTY;
        }
        let pitch = self.grid_viewport.w / self.columns as i32;
        self.header.project(Rect::new(
            self.grid_viewport.x + (index % self.columns) as i32 * pitch + (pitch - 60) / 2,
            self.grid_viewport.y + (index / self.columns) as i32 * self.row_height - self.scroll
                + 36 * (1024 - self.pool_phase(index)) / 1024
                + (self.row_height - (64 + self.label_font.height() * 2)).max(0) / 2,
            60,
            60,
        ))
    }
    pub fn control(&self, arrangement: &Arrangement, control: Control) -> Rect {
        if let Some(index) = arrangement
            .favorites()
            .iter()
            .position(|slot| *slot == Some(control))
        {
            self.favorite_slot(index)
        } else {
            arrangement
                .pool_index(control)
                .map_or(EMPTY, |index| self.pool(index))
        }
    }
    pub fn label(&self, r: Rect, pinned: bool, status: bool) -> Rect {
        let pitch = if pinned {
            self.grid_viewport.w / 5
        } else {
            self.grid_viewport.w / self.columns as i32
        };
        Rect::new(
            r.x + (r.w - pitch) / 2,
            r.y + r.h
                + 2
                + if status {
                    self.label_font.height() + 2
                } else {
                    0
                },
            pitch,
            self.label_font.height(),
        )
    }
    pub fn notifications(&self) -> Rect {
        if layout::desktop::ENABLED {
            Rect::new(
                self.favorites.x + (self.favorites.w - 44) / 2,
                self.lock.y,
                44,
                44,
            )
        } else {
            self.header
                .project(Rect::new(self.header.width - 68, 176, 44, 44))
        }
    }
    pub fn hit_control(&self, arrangement: &Arrangement, control: Control, x: i32, y: i32) -> bool {
        self.hit_rect(
            self.control(arrangement, control),
            arrangement.is_pinned(control),
            x,
            y,
        )
    }
    pub fn hit_rect(&self, r: Rect, pinned: bool, x: i32, y: i32) -> bool {
        if !pinned {
            let visible = r.intersection(self.grid_viewport);
            if visible.w < 44 || visible.h < 44 || !visible.contains(x, y) {
                return false;
            }
        }
        layout::circle_hit(r, x, y)
    }
    pub fn drop_slot(&self, x: i32, y: i32) -> Option<usize> {
        (0..5).find(|&index| self.favorite_slot(index).contains(x, y))
    }
    /// Every visible cell is available, including intentional empty positions.
    /// The range is bounded by the persisted placement capacity, not item count.
    pub fn visible_slots(&self) -> core::ops::Range<usize> {
        let first = (self.scroll.max(0) / self.row_height) as usize * self.columns;
        let padding = (self.row_height - (64 + self.label_font.height() * 2)).max(0) / 2;
        let end = ((self.scroll.max(0) + self.grid_viewport.h - padding - 44 + self.row_height)
            .max(0)
            / self.row_height) as usize
            * self.columns;
        first.min(GRID_CAPACITY)..end.min(GRID_CAPACITY)
    }
    pub fn drop_target(&self, x: i32, y: i32) -> Option<Destination> {
        if let Some(index) = self.drop_slot(x, y) {
            return Some(Destination::Favorite(index));
        }
        if !self.grid_viewport.contains(x, y) {
            return None;
        }
        let pitch = self.grid_viewport.w / self.columns as i32;
        self.visible_slots().find_map(|index| {
            let r = self.pool(index);
            let visible = r.intersection(self.grid_viewport);
            let cell = self.header.project(Rect::new(
                self.grid_viewport.x + (index % self.columns) as i32 * pitch,
                self.grid_viewport.y + (index / self.columns) as i32 * self.row_height
                    - self.scroll,
                pitch,
                self.row_height,
            ));
            (visible.w >= 44 && visible.h >= 44 && cell.contains(x, y))
                .then_some(Destination::Grid(index))
        })
    }
    pub fn max_scroll(&self, count: usize) -> i32 {
        (count.div_ceil(self.columns) as i32 * self.row_height - self.grid_viewport.h).max(0)
    }
    pub fn with_pool_scroll(mut self, count: usize, offset: i32) -> Self {
        self.scroll = offset.clamp(0, self.max_scroll(count));
        self
    }
    pub fn pool_scroll(&self) -> i32 {
        self.scroll
    }
    pub fn close_origin(&self, arrangement: &Arrangement, x: i32, y: i32) -> bool {
        !Control::ALL
            .into_iter()
            .any(|control| self.hit_control(arrangement, control, x, y))
            && !self.brightness.contains(x, y)
            && !self.privacy.contains(x, y)
    }
    pub fn label_alpha(&self) -> u8 {
        (launcher_space::reveal(self.progress, 512, 960) * 255 / 1024) as u8
    }
    /// A small row-wise reveal, relative to the visible viewport, preserves
    /// empty grid slots and has no per-icon animation state or deadline.
    pub fn pool_phase(&self, index: usize) -> i32 {
        let row = (index / self.columns) as i32 - self.scroll / self.row_height;
        let delay = row.clamp(0, 4) * 36;
        launcher_space::reveal(self.progress, 256 + delay, 848 + delay)
    }
    pub fn tools_alpha(&self) -> u8 {
        (launcher_space::reveal(self.progress, 384, 1024) * 255 / 1024) as u8
    }
    pub fn header_actions_alpha(&self) -> u8 {
        let (start, end) = if layout::desktop::ENABLED {
            (448, 896)
        } else {
            (896, 1024)
        };
        (launcher_space::reveal(self.progress, start, end) * 255 / 1024) as u8
    }
    pub fn source_alpha(&self) -> u8 {
        ((256 - self.progress).clamp(0, 256) * 255 / 256) as u8
    }
    pub fn secondary_alpha(&self) -> u8 {
        if self.progress <= 256 {
            self.source_alpha()
        } else {
            (launcher_space::reveal(self.progress, 448, 896) * 255 / 1024) as u8
        }
    }
    pub fn brightness_level(&self, x: i32) -> u8 {
        let x = if layout::desktop::ENABLED {
            x
        } else {
            self.header.handedness.x(x, 0, self.header.width)
        };
        let travel = (self.brightness.w - 48).max(1);
        (35 + x.saturating_sub(self.brightness.x + 24).clamp(0, travel) * 65 / travel) as u8
    }
    pub fn brightness_x(&self, level: u8) -> i32 {
        let x = self.brightness.x
            + 24
            + i32::from(level.clamp(35, 100) - 35) * (self.brightness.w - 48) / 65;
        if layout::desktop::ENABLED {
            x
        } else {
            self.header.handedness.x(x, 0, self.header.width)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_reveal_is_reversible_staggered_and_keeps_a_single_geometric_owner() {
        for hand in Handedness::ALL {
            let end = layout(hand, 1024, 800, Font::Small, 78, 0);
            let mut previous = layout(hand, 0, 800, Font::Small, 78, 0);
            for p in 1..=1024 {
                let current = layout(hand, p, 800, Font::Small, 78, 0);
                assert!(current.pool_phase(0) >= previous.pool_phase(0));
                assert!(current.pool_phase(0) >= current.pool_phase(5));
                assert!(current.pool(0).y <= previous.pool(0).y);
                assert!(current.pool(0).y >= end.pool(0).y);
                if p >= 512 {
                    assert!(current.clock.y + current.clock.h <= current.date.y);
                    assert!(current.date.y + current.date.h < current.battery.y);
                    assert!(current.battery.y + current.battery.h <= current.favorites.y);
                }
                assert_eq!(layout(hand, p, 800, Font::Small, 78, 0), current);
                previous = current;
            }
            assert!(layout(hand, 768, 800, Font::Small, 78, 0).label_alpha() > 128);
        }
    }
    fn layout(
        hand: Handedness,
        p: i32,
        height: i32,
        font: Font,
        label: i32,
        scroll: i32,
    ) -> ControlsLayout {
        ControlsLayout::for_viewport(HeaderLayout::new(480, hand), p, height, font, label, scroll)
    }
    #[test]
    fn endpoints_and_taller_viewports_keep_favorites_grid_and_tools_disjoint() {
        for hand in Handedness::ALL {
            let source = HeaderLayout::new(480, hand);
            let closed = layout(hand, 0, 800, Font::Small, 78, 0);
            assert_eq!(closed.logo, source.logo);
            assert_eq!(closed.clock, source.clock);
            assert_eq!(closed.battery, source.battery);
            for height in [800, 900, 1068, 1200, 1600] {
                let l = layout(hand, 1024, height, Font::Small, 78, 0);
                assert_eq!(l.logo, Rect::new(208, 24, 64, 64));
                assert_eq!(l.clock, Rect::new(96, 104, 288, 48));
                assert_eq!(l.date, Rect::new(96, 160, 288, 18));
                assert_eq!(l.battery, Rect::new(156, 190, 168, 28));
                assert_eq!(l.columns, 5);
                assert_eq!(l.privacy.y + l.privacy.h, height - 24);
                assert_eq!(l.grid_viewport.y + l.grid_viewport.h, l.brightness.y - 12);
                assert_eq!(l.brightness.h, 48);
                assert_eq!(l.privacy.h, 68);
                assert_eq!(l.battery_value, l.battery);
                assert!(l.battery_value.y + l.battery_value.h < l.favorites.y);
                assert!(l.favorites.y + l.favorites.h < l.grid_viewport.y);
                assert!(l.notice.y + l.notice.h < l.brightness.y);
                assert!(l.brightness.y + l.brightness.h < l.privacy.y);
                for level in 35..=100 {
                    assert!(l.brightness_level(l.brightness_x(level)).abs_diff(level) <= 1);
                }
                for i in 0..5 {
                    assert_eq!(l.drop_slot(l.favorite_slot(i).x + 28, 280), Some(i));
                }
            }
        }
    }
    #[test]
    fn drop_guides_admit_only_visible_cells_in_both_column_counts_and_hands() {
        for hand in Handedness::ALL {
            for (font, width) in [(Font::Small, 78), (Font::Label, 106)] {
                for height in [640, 800, 1200, 1600] {
                    for count in [7, 12, GRID_CAPACITY] {
                        let base = layout(hand, 1024, height, font, width, 0);
                        for offset in [0, 17, base.max_scroll(count)] {
                            let l = base.with_pool_scroll(count, offset);
                            for index in 0..GRID_CAPACITY {
                                let r = l.pool(index);
                                let visible = r.intersection(l.grid_viewport);
                                let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
                                let admitted = visible.w >= 44
                                    && visible.h >= 44
                                    && l.grid_viewport.contains(x, y);
                                if admitted {
                                    assert_eq!(l.drop_target(x, y), Some(Destination::Grid(index)));
                                } else {
                                    // A scrolled-out pool rectangle can overlap
                                    // a real favorite; it must never claim a grid drop.
                                    assert!(!matches!(
                                        l.drop_target(x, y),
                                        Some(Destination::Grid(_))
                                    ));
                                }
                                if admitted && l.grid_viewport.contains(x, r.y + 70) {
                                    assert_eq!(
                                        l.drop_target(x, r.y + 70),
                                        Some(Destination::Grid(index)),
                                        "labels belong to the same drop cell"
                                    );
                                }
                            }
                            for index in 0..5 {
                                let r = l.favorite_slot(index);
                                assert_eq!(
                                    l.drop_target(r.x + 28, r.y + 28),
                                    Some(Destination::Favorite(index))
                                );
                            }
                            assert_eq!(
                                l.drop_target(l.brightness.x + 24, l.brightness.y + 24),
                                None
                            );
                            assert_eq!(l.drop_target(-1, -1), None);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn every_favorite_occupancy_preserves_one_identity_and_visible_hits() {
        for hand in Handedness::ALL {
            for mask in 0..32 {
                let shortcuts =
                    core::array::from_fn(|i| ((mask >> i) & 1 != 0).then_some(Control::ALL[i]));
                let base = layout(hand, 1024, 800, Font::Small, 78, 0);
                let arrangement = Arrangement::restore(shortcuts, Control::ALL).unwrap();
                let max = base.max_scroll(arrangement.pool_count());
                for offset in [0, max] {
                    let base = layout(hand, 1024, 800, Font::Small, 78, 0);
                    let padding = base.pool(0).y - base.grid_viewport.y;
                    let l = layout(hand, 1024, 800, Font::Small, 78, padding + offset);
                    for (i, control) in Control::ALL.into_iter().enumerate() {
                        let r = l.control(&arrangement, control);
                        assert!(r.w >= 44 && r.h >= 44);
                        for earlier in &Control::ALL[..i] {
                            assert_ne!(r, l.control(&arrangement, *earlier));
                        }
                        if shortcuts.contains(&Some(control))
                            || r.intersection(l.grid_viewport) == r
                        {
                            assert!(l.hit_control(
                                &arrangement,
                                control,
                                r.x + r.w / 2,
                                r.y + r.h / 2
                            ));
                        }
                    }
                }
                for (i, slot) in shortcuts.into_iter().enumerate() {
                    if let Some(control) = slot {
                        assert_eq!(base.control(&arrangement, control), base.favorite_slot(i));
                    }
                }
            }
        }
    }
    #[test]
    fn the_single_battery_and_clock_have_no_left_detour_or_crossing() {
        for hand in Handedness::ALL {
            let header = HeaderLayout::new(480, hand);
            let mut previous = header.battery.x;
            for p in 0..=1024 {
                let l = layout(hand, p, 800, Font::Small, 78, 0);
                let overlap = l.battery.intersection(l.clock);
                assert!(overlap.w == 0 || overlap.h == 0, "p={p}, {hand:?}");
                let logo_clock = l.logo.intersection(l.clock);
                assert!(
                    logo_clock.w == 0 || logo_clock.h == 0,
                    "logo p={p}, {hand:?}"
                );
                if hand == Handedness::Right {
                    assert!(l.battery.x >= previous);
                } else {
                    assert!(l.battery.x <= previous);
                }
                previous = l.battery.x;
                if l.header_actions_alpha() > 0 {
                    for action in [l.lock, l.power] {
                        let overlap = action.intersection(l.logo);
                        assert!(overlap.w == 0 || overlap.h == 0, "action p={p}, {hand:?}");
                    }
                }
                for i in 0..5 {
                    let overlap = l.favorite_slot(i).intersection(l.clock);
                    assert!(
                        overlap.w == 0 || overlap.h == 0,
                        "favorite p={p}, {i}, {hand:?}"
                    );
                    let overlap = l.favorite_slot(i).intersection(l.battery);
                    assert!(overlap.w == 0 || overlap.h == 0, "favorite/battery p={p}");
                }
            }
        }
    }
    #[test]
    fn column_count_uses_logical_label_metrics_and_mirror_keeps_order() {
        let normal = layout(Handedness::Right, 1024, 800, Font::Small, 78, 0);
        let large = layout(Handedness::Right, 1024, 800, Font::Caption, 91, 0);
        assert_eq!(normal.columns, 5);
        assert_eq!(large.columns, 4);
        assert!(large.row_height >= 64 + Font::Caption.height() * 2);
        assert!(normal.row_height >= 64 + Font::Small.height() * 2);
        for p in [0, 128, 256, 512, 896, 1024] {
            let right = layout(Handedness::Right, p, 800, Font::Small, 78, 0);
            let left = layout(Handedness::Left, p, 800, Font::Small, 78, 0);
            for i in 0..5 {
                let r = right.favorite_slot(i);
                let l = left.favorite_slot(i);
                assert!((l.x - (480 - r.x - r.w)).abs() <= 1);
                assert_eq!((l.y, l.w, l.h), (r.y, r.w, r.h));
            }
        }
    }

    #[test]
    fn a_clipped_control_requires_at_least_44_visible_units_for_touch() {
        for hand in Handedness::ALL {
            for offset in [16, 17] {
                let base = layout(hand, 1024, 800, Font::Small, 78, 0);
                let padding = base.pool(0).y - base.grid_viewport.y;
                let l = layout(hand, 1024, 800, Font::Small, 78, padding + offset);
                let arrangement = Arrangement::restore([None; 5], Control::ALL).unwrap();
                let r = l.control(&arrangement, Control::Wifi);
                assert_eq!(r.intersection(l.grid_viewport).h, 60 - offset);
                assert_eq!(
                    l.hit_control(&arrangement, Control::Wifi, r.x + 30, r.y + 30),
                    offset == 16
                );
                assert!(!l.hit_control(&arrangement, Control::Wifi, r.x + 30, r.y));
            }
        }
    }
}
