//! Catalogue, shelves and groups share a bounded projection and gesture owner.
use super::*;
use crate::{
    Rect,
    launcher_space::LauncherLayout,
    library_layout::{self, LibraryPlacement},
};
use gen_desktop::orbit::{CATEGORIES, CategoryId, Item, Level, Tree};
#[derive(Clone, Copy)]
struct Capture {
    item: Item,
    category: Option<CategoryId>,
    catalogue: bool,
    revision: u64,
    start: (i32, i32),
    point: (i32, i32),
    grab: (i32, i32),
    moved: bool,
    hold: bool,
    tick: u64,
    group: Option<Item>,
    scroll_origin: i32,
    offsets: [i32; CATEGORIES],
}

#[derive(Clone, Copy)]
struct Pan {
    section: Option<usize>,
    start: (i32, i32),
    x: i32,
    origin: i32,
    captured: bool,
    resumed: bool,
    revision: u64,
    motion: super::motion::History,
}
#[derive(Clone, Copy)]
struct ShelfCoast {
    section: usize,
    cycle: i32,
    revision: u64,
    motion: super::motion::AlignedCoast,
}
#[derive(Clone, Copy)]
struct Pose {
    item: Item,
    category: Option<CategoryId>,
    catalogue: bool,
    x: i32,
    y: i32,
}
pub(crate) struct LibraryEdit {
    capture: Option<Capture>,
    candidate: Option<Tree>,
    expanded: bool,
    offsets: [i32; CATEGORIES],
    pan: Option<Pan>,
    coast: Option<ShelfCoast>,
    page: usize,
    page_from: i32,
    started: u64,
    until: u64,
    poses: [Option<Pose>; gen_desktop::orbit::MAX_ENTRIES],
    reflow_start: u64,
    reflow_until: u64,
    reflow_scroll: i32,
    group_motion: Option<crate::navigation::Motion<Level>>,
    expansion: Option<crate::navigation::Motion<bool>>,
}
impl LibraryEdit {
    pub const fn new() -> Self {
        Self {
            capture: None,
            candidate: None,
            expanded: false,
            offsets: [0; CATEGORIES],
            pan: None,
            coast: None,
            page: 0,
            page_from: 0,
            started: 0,
            until: 0,
            poses: [None; gen_desktop::orbit::MAX_ENTRIES],
            reflow_start: 0,
            reflow_until: 0,
            reflow_scroll: 0,
            group_motion: None,
            expansion: None,
        }
    }
}
impl UiState {
    fn settle_library_shelf(&mut self, section: usize, velocity: i32, now: u64) {
        let count = library_layout::section_items(
            self.library_tree(),
            library_layout::section(self.library_tree(), section),
        )
        .count() as i32;
        let step = self.launcher_layout(now).content.w / 5;
        if count <= 5 {
            self.library_edit.library.offsets[section] = 0;
            return;
        }
        // Only one continuation is retained. Switching rows commits the old
        // destination before replacing it; no fractional offset is stranded.
        if let Some(previous) = self.library_edit.library.coast.take()
            && previous.section != section
        {
            self.library_edit.library.offsets[previous.section] =
                previous.motion.destination().rem_euclid(previous.cycle);
        }
        let motion = super::motion::AlignedCoast::new(
            self.library_edit.library.offsets[section],
            velocity,
            step,
            now,
            self.reduced_motion,
        );
        self.library_edit.library.offsets[section] = motion.position(now).rem_euclid(count * step);
        self.library_edit.library.coast = motion.active(now).then_some(ShelfCoast {
            section,
            cycle: count * step,
            revision: self.desktop.revision(),
            motion,
        });
        self.mark_dirty();
    }
    pub(super) fn library_tree(&self) -> &Tree {
        self.library_edit
            .library
            .candidate
            .as_ref()
            .unwrap_or(self.desktop.orbit())
    }
    pub fn library_expanded(&self) -> bool {
        self.library_expandable() && self.library_edit.library.expanded
    }
    pub fn library_expandable(&self) -> bool {
        self.library_tree().apps().count() > library_layout::COLLAPSED
    }
    pub fn toggle_library_expanded(&mut self, now: u64) {
        if !self.library_expandable() {
            return;
        }
        self.cancel_library_edit();
        self.library_edit.library.expanded = !self.library_edit.library.expanded;
        if !self.reduced_motion {
            let expanded = self.library_expanded();
            self.library_edit.library.expansion = Some(crate::navigation::Motion::new(
                !expanded,
                expanded,
                crate::navigation::Direction::Forward,
                crate::navigation::Spec::new(crate::navigation::Animation::Fade, 220),
                now,
            ));
        }
        self.app_scroll.set_offset(0, self.library_scroll_max(now));
        self.mark_dirty();
    }
    fn library_projection(&self, l: LauncherLayout, scroll: i32) -> library_layout::Projection<'_> {
        library_layout::Projection::new(self.library_tree(), None, l, self.editing(), scroll)
            .configured(self.library_expanded(), self.library_edit.library.offsets)
    }
    pub(crate) fn library_count_for(&self, _level: Level) -> usize {
        self.library_projection(self.launcher_layout(self.last_frame), 0)
            .count()
    }
    pub fn library_add(&self, now: u64) -> Option<Rect> {
        (self.editing() && self.screen == Screen::Applications && !self.home_search_visible())
            .then(|| library_layout::add(self.launcher_layout(now)))
    }
    pub fn favorite_placement(&self, _index: usize, _now: u64) -> Option<(Item, Rect)> {
        None
    }
    pub(crate) fn favorite_placement_for(
        &self,
        _index: usize,
        _l: LauncherLayout,
        _now: u64,
    ) -> Option<(Item, Rect)> {
        None
    }
    pub fn library_placement(&self, index: usize, now: u64) -> Option<LibraryPlacement> {
        self.library_placements_for(None, self.launcher_layout(now), now)
            .nth(index)
    }
    pub(crate) fn library_placements_for(
        &self,
        _level: Level,
        l: LauncherLayout,
        now: u64,
    ) -> impl Iterator<Item = LibraryPlacement> + '_ {
        let scroll = self
            .search_source_scroll()
            .unwrap_or(self.app_scroll_offset());
        self.library_projection(l, scroll).map(move |mut p| {
            let (dx, dy) = if p.icon.h == 36 {
                (0, 0)
            } else {
                self.edit_offset(library_layout::edit_identity(p.item), now)
            };
            p.icon.x += dx;
            p.icon.y += dy;
            p.target.x += dx;
            p.target.y += dy;
            if self.library_new_cell(&p) {
                let shift = 16 * (1024 - self.library_expansion_progress(now)) / 1024;
                p.icon.y += shift;
                p.target.y += shift;
            }
            if let Some(d) = self.library_edit.library.capture.filter(|d| {
                d.item == p.item && d.catalogue == p.catalogue && d.category == p.category
            }) {
                let dx = d.point.0 - d.grab.0 - p.icon.x;
                let dy = d.point.1 - d.grab.1 - p.icon.y;
                p.icon.x += dx;
                p.icon.y += dy;
                p.target.x += dx;
                p.target.y += dy;
            } else if now < self.library_edit.library.reflow_until && !self.reduced_motion {
                let e = &self.library_edit.library;
                if let Some(old) = e
                    .poses
                    .iter()
                    .flatten()
                    .filter(|old| {
                        old.item == p.item
                            && old.category == p.category
                            && old.catalogue == p.catalogue
                    })
                    .min_by_key(|old| (old.x - p.icon.x).abs())
                {
                    let t = super::pager::ease(now.saturating_sub(e.reflow_start), 180);
                    let x = crate::launcher_space::mix(old.x, p.icon.x, t);
                    let y =
                        crate::launcher_space::mix(old.y + e.reflow_scroll - scroll, p.icon.y, t);
                    p.target.x += x - p.icon.x;
                    p.target.y += y - p.icon.y;
                    p.icon.x = x;
                    p.icon.y = y;
                }
            }
            p
        })
    }
    pub(crate) fn library_item_at(&self, x: i32, y: i32, now: u64) -> Option<LibraryPlacement> {
        self.library_placements_for(None, self.launcher_layout(now), now)
            .filter(|p| p.target.contains(x, y))
            .min_by_key(|p| {
                let dx = x - p.icon.x - p.icon.w / 2;
                let dy = y - p.icon.y - p.icon.h / 2;
                dx * dx + dy * dy
            })
    }
    pub(super) fn unfold_library(&mut self, level: Level, now: u64) {
        let previous = self.library_level();
        let motion = self.library_edit.library.group_motion;
        self.cancel_library_edit();
        self.launcher.restore(level, now);
        if previous != level && !self.reduced_motion {
            self.library_edit.library.group_motion = Some(
                if let Some(mut m) = motion.filter(|m| m.active(now) && m.source() == level) {
                    m.reverse(now);
                    m
                } else {
                    crate::navigation::Motion::new(
                        previous,
                        level,
                        crate::navigation::Direction::Forward,
                        crate::navigation::Spec::new(crate::navigation::Animation::Fade, 220),
                        now,
                    )
                },
            );
        }
        // Closing fades the page that was actually visible. A fresh group
        // starts at page zero; reversing its close keeps the same page.
        if level.is_some() && !motion.is_some_and(|m| m.active(now) && m.source() == level) {
            self.library_edit.library.page = 0;
            self.library_edit.library.page_from = 0;
        }
        self.press = None;
        self.drag = None;
        self.set_search_context_for_current_space();
        self.mark_dirty();
    }
    fn library_new_cell(&self, p: &LibraryPlacement) -> bool {
        !p.catalogue || p.index >= library_layout::COLLAPSED
    }
    fn library_expansion_progress(&self, now: u64) -> i32 {
        self.library_edit
            .library
            .expansion
            .map_or(1024, |m| m.progress(now))
    }
    pub(crate) fn library_cell_alpha(&self, p: &LibraryPlacement, now: u64) -> u8 {
        if self.library_new_cell(p) {
            (self.library_expansion_progress(now) * 255 / 1024) as u8
        } else {
            255
        }
    }
    pub(crate) fn group_presentation(
        &self,
        now: u64,
    ) -> Option<(gen_desktop::orbit::FolderId, Rect, u8)> {
        let motion = self
            .library_edit
            .library
            .group_motion
            .filter(|m| m.active(now));
        let level = self
            .library_level()
            .or_else(|| motion.and_then(|m| m.from.or(m.to)))?;
        let progress = motion.map_or(1024, |m| {
            if m.from.is_none() {
                m.progress(now)
            } else if m.to.is_none() {
                1024 - m.progress(now)
            } else {
                1024
            }
        });
        let mut panel = library_layout::group_panel(self.launcher_layout(now));
        panel.y += 16 * (1024 - progress) / 1024;
        Some((level, panel, (progress * 255 / 1024) as u8))
    }
    pub fn library_scroll_max(&self, now: u64) -> i32 {
        (self
            .library_projection(self.launcher_layout(now), 0)
            .height()
            - self.launcher_layout(now).apps_viewport().h)
            .max(0)
    }
    pub fn group_item_bounds(&self, item: Item, now: u64) -> Option<Rect> {
        let folder = self.library_level()?;
        let index = self
            .desktop
            .orbit()
            .children(Some(folder))?
            .iter()
            .flatten()
            .position(|i| *i == item)?;
        if index / library_layout::GROUP_PAGE != self.group_page() {
            return None;
        }
        let (_, panel, _) = self.group_presentation(now)?;
        let mut r = library_layout::group_item(panel, index % library_layout::GROUP_PAGE);
        r.x += self.group_offset(now);
        (r.intersection(panel) == r).then_some(r)
    }
    pub fn group_search_bounds(&self, now: u64) -> Option<Rect> {
        self.library_level()?;
        self.group_presentation(now)
            .map(|(_, panel, _)| library_layout::group_search(panel))
    }
    pub(crate) fn group_page(&self) -> usize {
        self.library_edit.library.page
    }
    pub(crate) fn group_offset(&self, now: u64) -> i32 {
        let e = &self.library_edit.library;
        if let Some(p) = e.pan.filter(|p| p.section.is_none() && p.captured) {
            return p.x - p.start.0;
        }
        if self.reduced_motion {
            0
        } else {
            e.page_from * (1024 - super::pager::ease(now.saturating_sub(e.started), 220)) / 1024
        }
    }
    pub(crate) fn group_count(&self) -> usize {
        self.library_level()
            .map_or(0, |id| self.desktop.orbit().count(Some(id)))
    }
    pub(crate) fn library_group_target(&self) -> Option<Item> {
        self.library_edit.library.capture.and_then(|c| c.group)
    }
    pub(super) fn library_pan_resumed(&self) -> bool {
        self.library_edit.library.pan.is_some_and(|p| p.resumed)
    }
    pub(crate) fn library_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if self.screen != Screen::Applications
            || self.modal.is_some()
            || self.home_search_visible()
            || self.session_covered()
        {
            self.library_edit.library.pan = None;
            return None;
        }
        if self.library_edit.library.capture.is_some() {
            return None;
        }
        let l = self.launcher_layout(now);
        let observed = self.motion_time(now);
        let folder = self.library_level();
        // A closing group retains visual ownership until its final frame.
        if folder.is_none() && self.group_presentation(now).is_some() {
            return Some(None);
        }
        if phase == Phase::Down {
            self.library_edit.library.pan = None;
            // Freeze the last presented offset. A stopping tap on this same
            // row cannot launch the icon that happens to pass under the finger.
            let coast = self.library_edit.library.coast;
            if folder.is_some() {
                let panel = self.group_presentation(now).unwrap().1;
                if library_layout::group_search(panel).contains(x, y) {
                    return None;
                }
                if !panel.contains(x, y)
                    || Rect::new(panel.x + panel.w - 52, panel.y + 8, 44, 44).contains(x, y)
                {
                    self.unfold_library(None, now);
                    return Some(None);
                }
                self.library_edit.library.pan = Some(Pan {
                    section: None,
                    start: (x, y),
                    x,
                    origin: 0,
                    captured: false,
                    resumed: false,
                    revision: self.desktop.revision(),
                    motion: super::motion::History::new(x, observed),
                });
                self.press = None;
                return Some(None);
            }
            if !self.editing() && library_layout::shelf_gesture_viewport(l).contains(x, y) {
                let category = self
                    .library_projection(l, self.app_scroll_offset())
                    .find(|p| {
                        p.icon.h == 36
                            && p.category.is_some()
                            && y >= p.icon.y + 36
                            && y < p.icon.y + library_layout::SHELF_HEIGHT
                    })
                    .and_then(|p| p.category);
                if let Some(section) = category.and_then(|id| {
                    (0..CATEGORIES)
                        .find(|i| library_layout::section(self.library_tree(), *i) == Some(id))
                }) && library_layout::section_items(self.library_tree(), category).count() > 5
                {
                    let resumed = coast
                        .is_some_and(|c| c.section == section && c.motion.active(self.last_frame));
                    if resumed {
                        self.library_edit.library.coast = None;
                    }
                    self.library_edit.library.pan = Some(Pan {
                        section: Some(section),
                        start: (x, y),
                        x,
                        origin: self.library_edit.library.offsets[section],
                        captured: false,
                        resumed,
                        revision: self.desktop.revision(),
                        motion: super::motion::History::new(x, observed),
                    });
                }
            }
            return None;
        }
        let mut pan = self.library_edit.library.pan?;
        if pan.revision != self.desktop.revision() {
            self.library_edit.library.pan = None;
            self.press = None;
            self.mark_dirty();
            return Some(None);
        }
        let dx = x - pan.start.0;
        let dy = y - pan.start.1;
        if !pan.captured && (dx.abs() > 12 || dy.abs() > 12) {
            if dx.abs() * 5 > dy.abs() * 6 {
                pan.captured = true;
                self.press = None;
            } else if folder.is_none() {
                self.library_edit.library.pan = None;
                if pan.resumed
                    && let Some(section) = pan.section
                {
                    self.settle_library_shelf(section, 0, now);
                }
                return None;
            }
        }
        if phase != Phase::Cancel && (phase != Phase::Up || x != pan.x) {
            pan.motion.observe(x, observed);
        }
        pan.x = x;
        if let Some(section) = pan.section.filter(|_| pan.captured) {
            let count = library_layout::section_items(
                self.library_tree(),
                library_layout::section(self.library_tree(), section),
            )
            .count() as i32;
            let sign = if l.handedness.mirrored() { -1 } else { 1 };
            self.library_edit.library.offsets[section] =
                (pan.origin - dx * sign).rem_euclid((count * (l.content.w / 5)).max(1));
        }
        self.library_edit.library.pan = Some(pan);
        if matches!(phase, Phase::Up | Phase::Cancel) {
            self.library_edit.library.pan = None;
            if phase == Phase::Cancel
                && let Some(section) = pan.section
            {
                self.library_edit.library.offsets[section] = pan.origin;
            }
            if (pan.captured || pan.resumed)
                && let Some(section) = pan.section
            {
                let velocity = if phase == Phase::Up && pan.captured {
                    l.handedness.direction(-pan.motion.velocity(observed, 1800))
                } else {
                    0
                };
                self.settle_library_shelf(section, velocity, now);
            }
            if let Some(id) = folder {
                if pan.captured {
                    let old = self.group_page();
                    let pages = self
                        .group_count()
                        .div_ceil(library_layout::GROUP_PAGE)
                        .max(1);
                    let next = if phase == Phase::Cancel {
                        old
                    } else if dx < -36 {
                        (old + 1).min(pages - 1)
                    } else if dx > 36 {
                        old.saturating_sub(1)
                    } else {
                        old
                    };
                    let e = &mut self.library_edit.library;
                    e.page = next;
                    e.page_from =
                        dx + (next as i32 - old as i32) * library_layout::group_panel(l).w;
                    e.started = now;
                    e.until = if self.reduced_motion { now } else { now + 220 };
                } else if phase == Phase::Up && dx.abs() < 14 && dy.abs() < 14 {
                    let item = self.desktop.orbit().children(Some(id)).and_then(|items| {
                        items
                            .iter()
                            .flatten()
                            .enumerate()
                            .skip(self.group_page() * library_layout::GROUP_PAGE)
                            .take(library_layout::GROUP_PAGE)
                            .find_map(|(_, item)| {
                                self.group_item_bounds(*item, now)?
                                    .inset(-10)
                                    .contains(x, y)
                                    .then_some(*item)
                            })
                    });
                    if let Some(item) = item {
                        return Some(self.activate(Self::radial_action(item), now));
                    }
                }
            }
        }
        if pan.captured || pan.resumed || folder.is_some() {
            self.mark_dirty();
            Some(None)
        } else {
            None
        }
    }
    fn remember_library_poses(&mut self, now: u64) {
        if self.reduced_motion {
            return;
        }
        let mut poses = [None; gen_desktop::orbit::MAX_ENTRIES];
        for (slot, p) in
            poses
                .iter_mut()
                .zip(self.library_placements_for(None, self.launcher_layout(now), now))
        {
            *slot = Some(Pose {
                item: p.item,
                category: p.category,
                catalogue: p.catalogue,
                x: p.icon.x,
                y: p.icon.y,
            });
        }
        let scroll = self.app_scroll_offset();
        let e = &mut self.library_edit.library;
        e.poses = poses;
        e.reflow_start = now;
        e.reflow_until = now + 180;
        e.reflow_scroll = scroll;
    }
    fn begin_library_drag(&mut self, p: LibraryPlacement, x: i32, y: i32, now: u64, hold: bool) {
        self.remember_library_poses(now);
        self.library_edit.library.pan = None;
        self.library_edit.library.capture = Some(Capture {
            item: p.item,
            category: p.category,
            catalogue: p.catalogue,
            revision: self.desktop.revision(),
            start: (x, y),
            point: (x, y),
            grab: (x - p.icon.x, y - p.icon.y),
            moved: false,
            hold,
            tick: now,
            group: None,
            scroll_origin: self.app_scroll_offset(),
            offsets: self.library_edit.library.offsets,
        });
        self.press = None;
        self.app_scroll.stop(self.library_scroll_max(now));
        self.mark_dirty();
    }
    pub(super) fn begin_library_hold(&mut self, now: u64) -> bool {
        if !self.library_hold_pending(now) {
            return false;
        }
        let mut press = self.press.unwrap();
        let item = self.library_item_at(press.x, press.y, now);
        self.remember_library_poses(now);
        self.begin_edit(now);
        if let Some(p) = item {
            self.begin_library_drag(p, press.x, press.y, now, true);
        } else {
            press.held = true;
            self.press = Some(press);
        }
        true
    }
    pub(crate) fn library_hold_pending(&self, now: u64) -> bool {
        self.modal.is_none()
            && self.library_level().is_none()
            && self.screen == Screen::Applications
            && !self.home_search_visible()
            && self.press.is_some_and(|p| {
                !p.moved
                    && !p.held
                    && now.saturating_sub(p.started) >= 450
                    && self.launcher_layout(now).apps_viewport().contains(p.x, p.y)
            })
    }
    pub(crate) fn cancel_library_edit(&mut self) {
        if let Some(d) = self.library_edit.library.capture {
            self.app_scroll
                .set_offset(d.scroll_origin, self.library_scroll_max(self.last_frame));
            self.library_edit.library.offsets = d.offsets;
        }
        let e = &mut self.library_edit.library;
        e.capture = None;
        e.candidate = None;
        e.pan = None;
        e.coast = None;
        e.until = 0;
        e.reflow_until = 0;
        e.group_motion = None;
        e.expansion = None;
        let step = self.launcher_layout(self.last_frame).content.w / 5;
        for offset in &mut self.library_edit.library.offsets {
            *offset = super::motion::AlignedCoast::aligned(*offset, step);
        }
    }
    fn track_library_drag(&mut self, x: i32, y: i32, now: u64) {
        let Some(mut d) = self.library_edit.library.capture else {
            return;
        };
        if d.revision != self.desktop.revision() {
            self.cancel_library_edit();
            return;
        }
        d.point = (x, y);
        d.moved |= (x - d.start.0).abs() > 12 || (y - d.start.1).abs() > 12;
        d.group = None;
        if d.moved {
            let l = self.launcher_layout(now);
            // Evaluate against committed geometry, never the moving dragged icon.
            let projection = library_layout::Projection::new(
                self.desktop.orbit(),
                None,
                l,
                self.editing(),
                self.app_scroll_offset(),
            )
            .configured(self.library_expanded(), self.library_edit.library.offsets);
            let target = projection
                .filter(|p| !p.catalogue && p.target.contains(x, y) && p.item != d.item)
                .min_by_key(|p| {
                    let dx = x - p.icon.x - p.icon.w / 2;
                    let dy = y - p.icon.y - p.icon.h / 2;
                    dx * dx + dy * dy
                });
            if let Some(p) = target {
                if !d.catalogue
                    && d.category.is_some()
                    && d.category == p.category
                    && matches!(d.item, Item::App(_))
                    && !matches!(p.item, Item::Category(_))
                    && (x - p.icon.x - p.icon.w / 2).abs() <= 16
                    && (y - p.icon.y - p.icon.h / 2).abs() <= 16
                {
                    d.group = Some(p.item);
                    self.library_edit.library.candidate = None;
                } else if let Item::App(id) = d.item {
                    let mut candidate = self.desktop.orbit().clone();
                    let result = if matches!(p.item, Item::Category(_)) {
                        p.category
                            .ok_or(gen_desktop::orbit::Error::Invalid)
                            .and_then(|cat| candidate.place_in_category(id, cat))
                    } else {
                        candidate.reorder(d.item, None, p.rank)
                    };
                    if result.is_ok()
                        && self.library_edit.library.candidate.as_ref() != Some(&candidate)
                    {
                        self.remember_library_poses(now);
                        self.library_edit.library.candidate = Some(candidate);
                    }
                } else if let Ok(candidate) = self.desktop.orbit().placement(d.item, None, p.rank)
                    && self.library_edit.library.candidate.as_ref() != Some(&candidate)
                {
                    self.remember_library_poses(now);
                    self.library_edit.library.candidate = Some(candidate);
                }
            }
        }
        self.library_edit.library.capture = Some(d);
        self.mark_dirty();
    }
    pub(super) fn library_edit_pointer(&mut self, x: i32, y: i32, phase: Phase, now: u64) -> bool {
        if self.library_edit.library.capture.is_some() {
            if phase == Phase::Cancel || self.session_covered() || self.modal.is_some() {
                self.cancel_library_edit();
                self.mark_dirty();
                return true;
            }
            if matches!(phase, Phase::Move | Phase::Up) {
                self.track_library_drag(x, y, now);
            }
            if phase == Phase::Up {
                self.remember_library_poses(now);
            }
            if phase == Phase::Up
                && let Some(d) = self.library_edit.library.capture.take()
            {
                if d.revision == self.desktop.revision() {
                    if d.moved
                        && self
                            .launcher_layout(now)
                            .apps_viewport()
                            .inset(-12)
                            .contains(x, y)
                    {
                        let candidate = if let (Item::App(app), Some(target)) = (d.item, d.group) {
                            self.desktop.orbit().grouped(app, target).ok()
                        } else {
                            self.library_edit.library.candidate.take()
                        };
                        if let Some(tree) = candidate {
                            let _ = self.desktop.apply_library(tree);
                            self.system_changed();
                        }
                    } else if !d.hold && !d.moved {
                        match d.item {
                            Item::App(id) => {
                                self.open_app_menu(id, now, false);
                                if let Some(menu) = self.app_menu.as_mut() {
                                    menu.anchor = Rect::new(
                                        d.start.0 - d.grab.0,
                                        d.start.1 - d.grab.1,
                                        if d.catalogue { 60 } else { 52 },
                                        if d.catalogue { 60 } else { 52 },
                                    );
                                }
                            }
                            Item::Folder(id) => {
                                self.orbit_action(orbit::OrbitAction::Manage(id), now)
                            }
                            Item::Category(id) => {
                                self.orbit_action(orbit::OrbitAction::ManageCategory(id), now)
                            }
                        }
                    }
                }
                self.library_edit.library.candidate = None;
                self.press = None;
                self.mark_dirty();
            }
            return true;
        }
        if self.editing()
            && self.screen == Screen::Applications
            && self.modal.is_none()
            && self.library_level().is_none()
            && !self.home_search_visible()
            && phase == Phase::Down
            && self.launcher_layout(now).apps_viewport().contains(x, y)
            && let Some(p) = self.library_item_at(x, y, now)
        {
            self.begin_library_drag(p, x, y, now, false);
            return true;
        }
        false
    }
    pub(crate) fn library_placement_dragged(&self, p: &LibraryPlacement) -> bool {
        p.icon.h != 36
            && self.library_edit.library.capture.is_some_and(|d| {
                d.item == p.item && d.category == p.category && d.catalogue == p.catalogue
            })
    }
    pub(crate) fn library_dragging(&self) -> bool {
        self.library_edit.library.capture.is_some()
    }
    fn library_edge_velocity(&self, now: u64) -> i32 {
        let Some(d) = self.library_edit.library.capture.filter(|d| d.moved) else {
            return 0;
        };
        let vp = self.launcher_layout(now).apps_viewport();
        let dy = if d.point.1 < vp.y + 44 {
            (d.point.1 - vp.y - 44).max(-44)
        } else if d.point.1 > vp.y + vp.h - 44 {
            (d.point.1 - vp.y - vp.h + 44).min(44)
        } else {
            0
        };
        if dy < 0 && self.app_scroll_offset() == 0
            || dy > 0 && self.app_scroll_offset() >= self.library_scroll_max(now)
        {
            0
        } else {
            dy * 8
        }
    }
    fn library_shelf_edge(&self, now: u64) -> Option<(usize, i32, i32)> {
        let d = self
            .library_edit
            .library
            .capture
            .filter(|d| d.moved && !d.catalogue)?;
        let category = d.category?;
        let section = (0..CATEGORIES)
            .find(|i| library_layout::section(self.library_tree(), *i) == Some(category))?;
        let count =
            library_layout::section_items(self.library_tree(), Some(category)).count() as i32;
        if count <= 5 || self.library_expanded() {
            return None;
        }
        let l = self.launcher_layout(now);
        let header = self
            .library_projection(l, self.app_scroll_offset())
            .find(|p| p.icon.h == 36 && p.category == Some(category))?;
        if !(header.icon.y + 36..header.icon.y + library_layout::SHELF_HEIGHT).contains(&d.point.1)
        {
            return None;
        }
        let distance = if d.point.0 < l.content.x + 28 {
            (d.point.0 - l.content.x - 28).max(-28)
        } else if d.point.0 > l.content.x + l.content.w - 28 {
            (d.point.0 - l.content.x - l.content.w + 28).min(28)
        } else {
            0
        };
        let velocity = l.handedness.direction(distance * 8);
        (velocity != 0).then_some((section, velocity, count * (l.content.w / 5)))
    }
    pub(super) fn advance_library_edit(&mut self, now: u64) {
        if self.session_covered() {
            self.cancel_library_edit();
            return;
        }
        if let Some(c) = self.library_edit.library.coast {
            if self.reduced_motion {
                self.library_edit.library.offsets[c.section] =
                    c.motion.destination().rem_euclid(c.cycle);
                self.library_edit.library.coast = None;
            } else if self.screen != Screen::Applications
                || self.modal.is_some()
                || self.home_search_visible()
                || self.editing()
                || c.revision != self.desktop.revision()
            {
                let step = self.launcher_layout(now).content.w / 5;
                self.library_edit.library.offsets[c.section] = super::motion::AlignedCoast::aligned(
                    self.library_edit.library.offsets[c.section],
                    step,
                );
                self.library_edit.library.coast = None;
            } else {
                self.library_edit.library.offsets[c.section] =
                    c.motion.position(now).rem_euclid(c.cycle);
                if !c.motion.active(now) {
                    self.library_edit.library.coast = None;
                }
            }
        }
        let Some(mut d) = self.library_edit.library.capture else {
            return;
        };
        let elapsed = now.saturating_sub(d.tick).min(32) as i32;
        d.tick = now;
        self.library_edit.library.capture = Some(d);
        let velocity = self.library_edge_velocity(now);
        if let Some((section, speed, cycle)) = self.library_shelf_edge(now) {
            self.library_edit.library.offsets[section] =
                (self.library_edit.library.offsets[section] + speed * elapsed / 1000)
                    .rem_euclid(cycle);
            self.track_library_drag(d.point.0, d.point.1, now);
        }
        if velocity != 0 {
            self.app_scroll.set_offset(
                self.app_scroll_offset() + velocity * elapsed / 1000,
                self.library_scroll_max(now),
            );
            self.track_library_drag(d.point.0, d.point.1, now);
        }
    }
    pub(crate) fn library_edit_animating(&self, now: u64) -> bool {
        self.library_edge_velocity(now) != 0
            || self.library_shelf_edge(now).is_some()
            || self
                .library_edit
                .library
                .coast
                .is_some_and(|c| c.motion.active(now))
            || now < self.library_edit.library.until
            || now < self.library_edit.library.reflow_until
            || self
                .library_edit
                .library
                .group_motion
                .is_some_and(|m| m.active(now))
            || self
                .library_edit
                .library
                .expansion
                .is_some_and(|m| m.active(now))
    }
    pub(crate) fn library_edit_final_frame(&self, now: u64) -> bool {
        self.library_edit
            .library
            .coast
            .is_some_and(|c| c.motion.final_frame(now, self.last_frame))
            || (self.last_frame < self.library_edit.library.until
                && now >= self.library_edit.library.until)
            || (self.last_frame < self.library_edit.library.reflow_until
                && now >= self.library_edit.library.reflow_until)
            || self
                .library_edit
                .library
                .group_motion
                .is_some_and(|m| m.active(self.last_frame) && !m.active(now))
            || self
                .library_edit
                .library
                .expansion
                .is_some_and(|m| m.active(self.last_frame) && !m.active(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn held_shelf_edges_scroll_circularly_and_cancel_restores_the_original_projection() {
        let shell = Shell::new();
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        let category = ui.desktop.create_category(None, "Outils").unwrap();
        for id in [
            AppId::Notes,
            AppId::Camera,
            AppId::Settings,
            AppId::Atlas,
            AppId::Phone,
            AppId::Contacts,
            AppId::Messages,
        ] {
            ui.desktop.place_in_category(id, category).unwrap();
        }
        ui.navigate(Screen::Applications, 0);
        ui.advance(300);
        ui.presented(300);
        ui.begin_edit(400);
        let p = ui
            .library_projection(ui.launcher_layout(400), 0)
            .find(|p| !p.catalogue && p.item == Item::App(AppId::Camera))
            .unwrap();
        let (x, y) = (p.icon.x + p.icon.w / 2, p.icon.y + p.icon.h / 2);
        ui.begin_library_drag(p, x, y, 400, true);
        let edge = ui.launcher_layout(400).content;
        ui.track_library_drag(edge.x + edge.w - 2, y, 430);
        let before = ui.desktop.orbit().clone();
        ui.advance_library_edit(462);
        assert!(ui.library_edit.library.offsets[0] > 0);
        assert_eq!(*ui.desktop.orbit(), before);
        ui.cancel_library_edit();
        assert_eq!(ui.library_edit.library.offsets, [0; CATEGORIES]);
        assert!(!ui.library_edit_animating(500));
    }
    #[test]
    fn edit_storage_is_bounded_geometry_and_one_transactional_tree() {
        extern crate std;
        let bytes = core::mem::size_of::<LibraryEdit>();
        std::println!(
            "LIBRARY_EDIT_METADATA bytes={bytes} tree={} pose={}",
            core::mem::size_of::<Tree>(),
            core::mem::size_of::<Pose>()
        );
        assert!(bytes <= 16 * 1024);
    }
}
