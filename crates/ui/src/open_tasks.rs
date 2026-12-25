//! One borrowed, identity-based projection for the Home bar and side rails.
//! Geometry is pure: no scene copies, allocations or service access.
use crate::{
    Rect,
    launcher_space::{mix, morph},
};
use gen_app_contract::{APP_CAPACITY, AppId};

/// Two rows of at most six complete cells on the 480-unit logical viewport.
pub const HOME_CAPACITY: usize = 12;
pub const HOME_STEP: i32 = 72;
pub const RAIL_STEP: i32 = 64;

pub trait Identity {
    fn app_id(&self) -> AppId;
}
impl Identity for AppId {
    fn app_id(&self) -> AppId {
        *self
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placement {
    pub app: AppId,
    pub target: Rect,
    pub icon: Rect,
    pub label: Rect,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub viewport: Rect,
    pub progress: i32,
    pub scroll: i32,
    pub count: usize,
    home: Rect,
    rail: Rect,
    mirrored: bool,
    reversed_rail: bool,
    columns: usize,
    rows: usize,
    home_surface_height: i32,
}
impl Layout {
    /// Only the Home surface fades. Stable app identities keep their complete
    /// opacity while moving into the rail, including a reversed gesture.
    pub fn surface_alpha(self) -> u8 {
        (255 * (1024 - crate::navigation::reveal(self.progress, 0, 256)) / 1024) as u8
    }
    /// The icon viewport grows to accommodate a column, but its Home glass
    /// never grows into that column. Keep the fading plate bottom-anchored at
    /// its original height. At Home retain the live dismissal/reflow rectangle.
    pub fn surface_bounds(self) -> Rect {
        if self.progress == 0 {
            self.viewport
        } else {
            Rect::new(
                self.viewport.x,
                self.viewport.y + self.viewport.h - self.home_surface_height,
                self.viewport.w,
                self.home_surface_height,
            )
        }
    }
    pub fn new(home: Rect, rail: Rect, progress: i32, count: usize, scroll: i32) -> Self {
        let progress = progress.clamp(0, 1024);
        let count = count.min(APP_CAPACITY);
        let max_columns = ((home.w - 16) / HOME_STEP).clamp(1, (HOME_CAPACITY / 2) as i32) as usize;
        let rows = if count > max_columns { 2 } else { 1 };
        // Fill the available width before starting a second row. Balancing
        // rows first made six live apps collapse to a narrow 3-by-2 capsule.
        let columns = count.clamp(1, max_columns);
        let width = columns as i32 * HOME_STEP + 16;
        let height = rows as i32 * HOME_STEP + 8;
        let home = Rect::new(
            home.x + (home.w - width) / 2,
            home.y + home.h - height,
            width,
            height,
        );
        let mut layout = Self {
            viewport: morph(home, rail, progress),
            progress,
            count,
            scroll: 0,
            home,
            rail,
            mirrored: false,
            reversed_rail: false,
            columns,
            rows,
            home_surface_height: height,
        };
        layout.scroll = scroll.clamp(0, layout.max_scroll());
        layout
    }
    /// Compose the retained Home reflow before migrating its viewport. Icon
    /// destinations remain canonical; the fading plate never grows into a rail.
    pub(crate) fn with_home_reflow(mut self, from: Rect, progress: i32) -> Self {
        let home = morph(from, self.home, progress);
        self.home_surface_height = home.h;
        self.viewport = morph(home, self.rail, self.progress);
        self
    }
    pub fn with_handedness(mut self, handedness: gen_desktop::Handedness) -> Self {
        self.mirrored = handedness.mirrored();
        self
    }
    /// Reverse only the vertical destination, keeping Home and task identities.
    pub fn with_reversed_rail(mut self, reversed: bool) -> Self {
        self.reversed_rail = reversed;
        self
    }
    /// The scroll anchor must distinguish the two rails at the same extent.
    pub(crate) fn anchor_progress(self) -> i32 {
        if self.reversed_rail {
            -self.progress
        } else {
            self.progress
        }
    }
    fn rail_index(self, index: usize) -> usize {
        if self.reversed_rail {
            self.count.saturating_sub(1).saturating_sub(index)
        } else {
            index
        }
    }
    pub fn step(self) -> i32 {
        mix(HOME_STEP, RAIL_STEP, self.progress)
    }
    pub fn item_top(self, index: usize) -> i32 {
        let index = index.min(APP_CAPACITY);
        mix(
            self.home_column(index) as i32 * HOME_STEP,
            self.rail_index(index) as i32 * RAIL_STEP,
            self.progress,
        )
    }
    pub fn max_scroll(self) -> i32 {
        let pages = self.count.div_ceil(self.columns * self.rows);
        let home = pages.saturating_sub(1) as i32 * self.columns as i32 * HOME_STEP;
        let rail = (self.count as i32 * RAIL_STEP - self.rail.h).max(0);
        mix(home, rail, self.progress)
    }
    fn home_column(self, index: usize) -> usize {
        index / (self.columns * self.rows) * self.columns + index % self.columns
    }
    pub fn item(self, app: AppId, index: usize) -> Placement {
        let row = index / self.columns % self.rows;
        let row_start = index / self.columns * self.columns;
        let row_count = self.count.saturating_sub(row_start).min(self.columns);
        let inset = 8 + (self.columns - row_count) as i32 * HOME_STEP / 2;
        let column = self.home_column(index) as i32;
        let home_x = if self.mirrored {
            self.home.x + self.home.w - inset - (column + 1) * HOME_STEP
        } else {
            self.home.x + inset + column * HOME_STEP
        };
        let mut home = Rect::new(
            home_x,
            self.home.y + 4 + row as i32 * HOME_STEP,
            HOME_STEP,
            HOME_STEP,
        );
        home.x += if self.mirrored {
            self.scroll
        } else {
            -self.scroll
        };
        let rail = self.rail_target(index);
        let target = morph(home, rail, self.progress);
        let size = mix(52, 48, self.progress);
        let icon = Rect::new(
            target.x + (target.w - size) / 2,
            target.y + (target.h - size) / 2,
            size,
            size,
        );
        Placement {
            app,
            target,
            icon,
            label: Rect::new(target.x, icon.y + size + 2, target.w, 18),
        }
    }
    fn rail_target(self, index: usize) -> Rect {
        Rect::new(
            self.rail.x + (self.rail.w - 48) / 2,
            self.rail.y
                + (self.rail.h - self.count as i32 * RAIL_STEP).max(0)
                + self.rail_index(index) as i32 * RAIL_STEP
                - self.scroll,
            48,
            RAIL_STEP,
        )
    }
    /// A retained public Home pose follows the same rail destination as its
    /// live identity, even while a separate row collapse is still running.
    pub(crate) fn project_home_icon(self, from: Rect, index: usize) -> Rect {
        let target = self.rail_target(index);
        let icon = Rect::new(target.x, target.y + (RAIL_STEP - 48) / 2, 48, 48);
        morph(from, icon, self.progress)
    }
    pub fn hit(self, placement: Placement, x: i32, y: i32) -> bool {
        let target = placement.target.intersection(self.viewport);
        target.w >= 48 && target.h >= 48 && target.contains(x, y)
    }
    pub fn snap_scroll(self, offset: i32) -> i32 {
        if self.progress == 0 {
            ((offset + HOME_STEP / 2) / HOME_STEP * HOME_STEP).clamp(0, self.max_scroll())
        } else {
            offset.clamp(0, self.max_scroll())
        }
    }
}

pub struct Projection<'a, T> {
    entries: &'a [Option<T>],
    layout: Layout,
    next: usize,
}
impl<'a, T: Identity> Projection<'a, T> {
    pub fn new(entries: &'a [Option<T>], layout: Layout) -> Self {
        Self {
            entries,
            layout,
            next: 0,
        }
    }
}
impl<T: Identity> Iterator for Projection<'_, T> {
    type Item = Placement;
    fn next(&mut self) -> Option<Self::Item> {
        while self.next < self.entries.len().min(APP_CAPACITY) {
            let index = self.next;
            self.next += 1;
            let Some(entry) = &self.entries[index] else {
                continue;
            };
            let placement = self.layout.item(entry.app_id(), index);
            let visible = placement.target.intersection(self.layout.viewport);
            if visible.w > 0 && visible.h > 0 {
                return Some(placement);
            }
        }
        None
    }
}
