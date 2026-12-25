//! Pure launcher composition. The same geometry owns pixels and pointer targets.
//! Positions are Q10; only the containers deform, never their text or icons.
use crate::{HEIGHT, Rect, WIDTH, layout};
use gen_desktop::Handedness;

pub const SEARCH_HEIGHT: i32 = 60;
pub const SEARCH_GAP: i32 = 16;
pub const COMMUNICATION_CONTENT_GAP: i32 = 8;
// +20% over the previous 86-unit control, rounded to a centered, even diameter.
pub const HOME_SEARCH_DIAMETER: i32 = if layout::desktop::ENABLED { 72 } else { 104 };
// +40% over the previous 28-unit glyph, rounded to the nearest pixel.
pub const HOME_SEARCH_ICON_SIZE: i32 = if layout::desktop::ENABLED { 28 } else { 39 };
/// The broad corner cuts across the old L instead of waiting at its elbow.
/// Geometry only: it uses the same gesture progress, with no retained state.
struct SearchRoute {
    horizontal: i32,
    vertical: i32,
}
impl SearchRoute {
    fn new() -> Self {
        Self {
            horizontal: WIDTH as i32 / 2 - LauncherLayout::RAIL / 2,
            vertical: HEIGHT as i32 / 2 - 108,
        }
    }
    fn progress(progress: i32) -> i32 {
        let remaining = 1024 - progress.clamp(0, 1024);
        1024 - remaining * remaining / 1024
    }
    fn offset(&self, progress: i32) -> (i32, i32) {
        let t = i64::from(Self::progress(progress));
        // Cubic controls (2H/3, 0), (H, 2V/3) make a broad, short turn:
        // sideways first, then upward before the clock finishes entering.
        // Quadratic ease-out advances this control without changing the clock
        // or introducing a second timer; reversing a gesture retraces it.
        (
            self.horizontal
                - (i64::from(self.horizontal) * (1024 - t).pow(2) / (1024 * 1024)) as i32,
            (i64::from(self.vertical) * t * t * (2048 - t) / (1024 * 1024 * 1024)) as i32,
        )
    }
}
/// Circle and glyph compact together during the approach.
fn search_compaction(progress: i32) -> i32 {
    reveal(SearchRoute::progress(progress), 0, 512)
}
/// The row is reserved before the control crosses into the content column.
pub fn search_insertion(progress: i32) -> i32 {
    (SEARCH_HEIGHT + SEARCH_GAP) * (progress.clamp(0, 1024) * 2).min(1024) / 1024
}

pub fn physical_rect(mut rect: Rect, handedness: Handedness) -> Rect {
    rect.x = handedness.x(rect.x, rect.w, WIDTH as i32);
    rect
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LauncherSpace {
    Widgets,
    Home,
    Applications,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LauncherLayout {
    pub rail: Rect,
    pub clock: Rect,
    pub date: Rect,
    pub search: Rect,
    pub communication: Rect,
    pub communication_close: Rect,
    pub communication_gesture: Rect,
    pub open_tasks_home: Rect,
    pub open_tasks_rail: Rect,
    pub content: Rect,
    pub progress: i32,
    pub communication_progress: i32,
    pub space: LauncherSpace,
    pub handedness: Handedness,
    pub search_inset: i32,
    pub search_progress: i32,
    translation: i32,
}

pub fn mix(a: i32, b: i32, progress: i32) -> i32 {
    (i64::from(a) + (i64::from(b) - i64::from(a)) * i64::from(progress.clamp(0, 1024)) / 1024)
        as i32
}
pub fn morph(a: Rect, b: Rect, p: i32) -> Rect {
    Rect::new(
        mix(a.x, b.x, p),
        mix(a.y, b.y, p),
        mix(a.w, b.w, p),
        mix(a.h, b.h, p),
    )
}

/// Reversible, bounded reveal driven by the owning gesture, never a second timer.
pub fn reveal(progress: i32, start: i32, end: i32) -> i32 {
    crate::navigation::reveal(progress, start, end)
}

impl LauncherLayout {
    pub const RAIL: i32 = if layout::desktop::ENABLED { 80 } else { 64 };
    pub fn new(position: i32, push: i32) -> Self {
        let signed = position.clamp(0, 2048) - 1024;
        let progress = signed.abs();
        let left = signed >= 0;
        let rail_x = if left { 0 } else { WIDTH as i32 - Self::RAIL };
        let rail = Rect::new(
            rail_x,
            layout::HEADER_HEIGHT + 12,
            Self::RAIL,
            HEIGHT as i32 - layout::HEADER_HEIGHT - 24,
        );
        let target = |y| Rect::new(rail_x + (Self::RAIL - 48) / 2, y, 48, 48);
        let content = layout::desktop::column(
            Rect::new(
                if left { Self::RAIL + 12 } else { 12 },
                84,
                WIDTH as i32 - Self::RAIL - 24,
                HEIGHT as i32 - 108,
            ),
            if left { 896 } else { 640 },
        );
        let bottom = HEIGHT as i32 - 88;
        let (dx, dy) = SearchRoute::new().offset(progress);
        let search_x = WIDTH as i32 / 2 + if left { -dx } else { dx };
        let search_y = HEIGHT as i32 / 2 - dy;
        // An even diameter keeps the physical centre identical after mirroring.
        let diameter = (mix(HOME_SEARCH_DIAMETER, 48, search_compaction(progress)) + 1) / 2 * 2;
        let search = Rect::new(
            search_x - diameter / 2,
            search_y - diameter / 2,
            diameter,
            diameter,
        );
        let clock = morph(
            Rect::new(24, 112, WIDTH as i32 - 48, 96),
            Rect::new(rail_x + 8, 152, Self::RAIL - 16, 72),
            progress,
        );
        Self {
            rail,
            clock,
            date: Rect::new(24, 84, WIDTH as i32 - 48, 20),
            search,
            communication: morph(
                // The communication capsule keeps its footprint during task dismissal.
                Rect::new((WIDTH as i32 - 216) / 2, bottom + 8, 216, 64),
                target(bottom),
                progress,
            ),
            communication_close: target(bottom),
            communication_gesture: Rect::new(
                0,
                HEIGHT as i32 * 3 / 4,
                WIDTH as i32,
                HEIGHT as i32 - HEIGHT as i32 * 3 / 4,
            ),
            open_tasks_home: Rect::new(12, bottom - 88, WIDTH as i32 - 24, 80),
            open_tasks_rail: Rect::new(target(284).x, 284, 48, (bottom - 300).max(0)),
            content,
            progress,
            communication_progress: 0,
            space: if signed < 0 {
                LauncherSpace::Widgets
            } else if signed > 0 {
                LauncherSpace::Applications
            } else {
                LauncherSpace::Home
            },
            handedness: Handedness::Right,
            search_inset: 0,
            search_progress: 0,
            translation: 0,
        }
        .translated(push)
    }
    /// The home glyph scales back to its compact size in the side spaces.
    pub fn search_icon(&self) -> Rect {
        let size = mix(
            mix(HOME_SEARCH_ICON_SIZE, 20, search_compaction(self.progress)),
            20,
            self.communication_progress,
        );
        Rect::new(
            self.search.x + (self.search.w - size) / 2,
            self.search.y + (self.search.h - size) / 2,
            size,
            size,
        )
    }
    /// Explicit mouse destinations complement gestures on the desktop.
    pub fn desktop_destination(&self, applications: bool) -> Rect {
        Rect::new(
            if applications {
                self.communication.x + self.communication.w + 24
            } else {
                self.communication.x - 104
            },
            self.communication.y,
            80,
            64,
        )
    }
    /// Mirror physical anchors only; identities and text retain their meaning.
    pub fn with_handedness(mut self, handedness: Handedness) -> Self {
        if self.handedness != handedness {
            for r in [
                &mut self.rail,
                &mut self.clock,
                &mut self.date,
                &mut self.search,
                &mut self.communication,
                &mut self.communication_close,
                &mut self.communication_gesture,
                &mut self.open_tasks_home,
                &mut self.open_tasks_rail,
                &mut self.content,
            ] {
                *r = physical_rect(*r, Handedness::Left);
            }
        }
        self.handedness = handedness;
        self
    }
    /// Translate one captured composition without recomputing its identities.
    pub fn translated(mut self, dy: i32) -> Self {
        for r in [
            &mut self.rail,
            &mut self.clock,
            &mut self.date,
            &mut self.search,
            &mut self.communication,
            &mut self.communication_close,
            &mut self.communication_gesture,
            &mut self.open_tasks_home,
            &mut self.open_tasks_rail,
            &mut self.content,
        ] {
            r.y = r.y.saturating_add(dy);
        }
        self.translation = self.translation.saturating_add(dy);
        self
    }
    /// The lower capsule becomes the workspace's navigation, while the clock
    /// and contextual search make room above it. No second full-screen surface.
    pub fn with_communication(mut self, progress: i32) -> Self {
        let p = progress.clamp(0, 1024);
        self.communication_progress = p;
        let column = self.communication_canvas();
        let target =
            |x, y, w, h| physical_rect(Rect::new(x, y + self.translation, w, h), self.handedness);
        self.clock = morph(self.clock, target(column.x + 36, 82, 192, 48), p);
        self.search = morph(self.search, target(column.x + column.w - 72, 84, 48, 48), p);
        let previous_y = self.communication.y;
        self.communication = morph(
            self.communication,
            target(column.x + 24, 170, column.w - 48, 52),
            p,
        );
        self.open_tasks_home.y += self.communication.y - previous_y;
        self.open_tasks_rail.y += self.communication.y - previous_y;
        self.communication_close = morph(
            self.communication_close,
            target(column.x + column.w - 132, 84, 48, 48),
            p,
        );
        self
    }
    pub fn with_search_insertion(mut self, progress: i32) -> Self {
        self.search_progress = progress.clamp(0, 1024);
        if self.space == LauncherSpace::Home && self.communication_progress == 0 {
            return self;
        }
        let inset = search_insertion(progress);
        let delta = inset - self.search_inset;
        self.content.y += delta;
        self.content.h = (self.content.h - delta).max(0);
        if self.communication_progress > 0 {
            self.clock.y += delta;
            self.communication.y += delta;
            self.communication_close.y += delta;
        }
        self.search_inset = inset;
        self
    }
    pub fn search_slot(&self) -> Rect {
        if self.communication_progress > 0 {
            let column = self.communication_canvas();
            Rect::new(
                column.x + 24,
                84 + self.translation,
                column.w - 48,
                SEARCH_HEIGHT,
            )
        } else {
            Rect::new(
                self.content.x,
                self.content.y - self.search_inset,
                self.content.w,
                SEARCH_HEIGHT,
            )
        }
    }
    pub fn communication_header(&self) -> Rect {
        let column = self.communication_canvas();
        Rect::new(
            column.x + 24,
            82 + self.search_inset + self.translation,
            column.w - 48,
            80,
        )
    }
    pub fn communication_title(&self) -> Rect {
        let column = self.communication_canvas();
        Rect::new(
            column.x + 36,
            self.clock.y + self.clock.h + 4,
            column.w - 72,
            18,
        )
    }
    fn communication_canvas(&self) -> Rect {
        layout::desktop::column(layout::CANVAS, 480)
    }
    pub fn communication_body(&self) -> Rect {
        let column = self.communication_canvas();
        Rect::new(
            column.x,
            230 + self.search_inset + self.translation,
            column.w,
            (HEIGHT as i32 - 262 - self.search_inset).max(0),
        )
    }
    pub fn communication_contact(&self, index: usize) -> Rect {
        let index = index.min(gen_app_contract::communication::CONTACTS - 1);
        physical_rect(
            Rect::new(
                self.communication_canvas().x + 24 + (index % 2) as i32 * 222,
                self.communication_body().y + (index / 2) as i32 * 108,
                210,
                96,
            ),
            self.handedness,
        )
    }
    pub fn communication_contact_favorite(&self, index: usize) -> Rect {
        let card = self.communication_contact(index);
        Rect::new(
            card.x + self.handedness.x(card.w - 48, 48, card.w),
            card.y,
            48,
            48,
        )
    }
    pub fn communication_contact_name(&self, index: usize) -> Rect {
        let card = self.communication_contact(index);
        let width = card.w - 62;
        Rect::new(
            card.x + self.handedness.x(14, width, card.w),
            card.y + 16,
            width,
            32,
        )
    }
    pub fn communication_contact_action(&self, index: usize) -> Rect {
        if index == 0 {
            return layout::navigation::back(
                Rect::new(
                    self.communication_canvas().x + 24,
                    self.communication_body().y,
                    self.communication_canvas().w - 48,
                    48,
                ),
                self.handedness,
            );
        }
        physical_rect(
            Rect::new(
                self.communication_canvas().x + 64 + (index.min(3) - 1) as i32 * 144,
                self.communication_body().y + 190,
                64,
                64,
            ),
            self.handedness,
        )
    }
    pub fn communication_call_tab(&self, index: usize) -> Rect {
        physical_rect(
            Rect::new(
                self.communication_canvas().x + 24 + index.min(2) as i32 * 146,
                self.communication_body().y,
                140,
                40,
            ),
            self.handedness,
        )
    }
    pub fn communication_history_filter(&self, index: usize) -> Rect {
        physical_rect(
            Rect::new(
                self.communication_canvas().x + 24 + index.min(2) as i32 * 154,
                self.communication_body().y + 60,
                144,
                44,
            ),
            self.handedness,
        )
    }
    pub fn communication_action(&self) -> Rect {
        let body = self.communication_body();
        physical_rect(
            Rect::new(body.x + 24, body.y + body.h - 56, 432, 48),
            self.handedness,
        )
    }
    pub fn communication_draft(&self) -> Rect {
        let body = self.communication_body();
        Rect::new(body.x + 24, body.y, 432, (body.h - 148).clamp(160, 280))
    }
    pub fn communication_tab(&self, index: usize) -> Rect {
        let width = self.communication.w / 3;
        let index = if self.handedness.mirrored() {
            2 - index.min(2)
        } else {
            index.min(2)
        };
        Rect::new(
            self.communication.x + index as i32 * width + 2,
            self.communication.y,
            width - 4,
            self.communication.h,
        )
    }
    /// The communication glyphs converge before giving way to the close mark.
    /// The drop owner supplies the reversible visibility, including cancellation.
    pub fn communication_icon(&self, index: usize, drop: i32) -> Rect {
        let tab = self.communication_tab(index);
        let center = self.communication.x + (self.communication.w - 24) / 2;
        let compact = self.progress * (1024 - self.communication_progress) / 1024;
        let x = mix(tab.x + (tab.w - 24) / 2, center, compact);
        Rect::new(
            mix(x, center, reveal(drop, 0, 768)),
            self.communication.y + (self.communication.h - 24) / 2
                - 8 * self.communication_progress / 1024,
            24,
            24,
        )
    }
    pub fn communication_content_offset(&self) -> i32 {
        // The body follows the actual moving tab bar. It cannot overtake it
        // or cross the clock during an interrupted opening/closing gesture.
        self.communication.y + self.communication.h + COMMUNICATION_CONTENT_GAP
            - self.communication_body().y
    }
    pub fn library_add(&self) -> Rect {
        layout::navigation::companion(self.library_actions(), self.handedness)
    }
    pub fn library_back(&self) -> Rect {
        layout::navigation::back(self.library_actions(), self.handedness)
    }
    pub(crate) fn library_actions(&self) -> Rect {
        // The two title blocks occupy 88 units. One action row is centered
        // over that complete block, rather than attaching one action to each.
        Rect::new(self.content.x, self.content.y + 22, self.content.w - 4, 44)
    }
    pub fn app(&self, index: usize, scroll: i32) -> Rect {
        let columns = layout::APP_COLUMNS;
        let cell = self.content.w / columns as i32;
        self.content_rect(Rect::new(
            self.content.x + (index % columns) as i32 * cell + (cell - 60) / 2,
            self.content.y + 90 + (index / columns) as i32 * 108 - scroll,
            60,
            60,
        ))
    }
    pub fn apps_viewport(&self) -> Rect {
        Rect::new(
            self.content.x,
            self.content.y + 90,
            self.content.w,
            (self.content.h - 90).max(0),
        )
    }
    pub fn favorites(&self) -> Rect {
        Rect::new(
            self.content.x,
            self.content.y + self.content.h - 104,
            self.content.w,
            104,
        )
    }
    pub fn favorite(&self, index: usize) -> Rect {
        self.content_rect(Rect::new(
            self.content.x + (index % 6) as i32 * (self.content.w / 6),
            self.content.y + self.content.h - 74,
            48,
            48,
        ))
    }
    pub fn widget(&self, cell: u8, span: u8, scroll: i32) -> Rect {
        self.widget_sized(cell, span, 2, scroll)
    }
    pub fn widget_column_step(&self) -> i32 {
        (self.content.w + 12) / 4
    }
    pub fn widget_step(&self) -> i32 {
        if layout::desktop::ENABLED {
            self.widget_column_step().min(96)
        } else {
            self.widget_column_step()
        }
    }
    pub fn widget_sized(&self, cell: u8, span: u8, height: u8, scroll: i32) -> Rect {
        let step = self.widget_step();
        self.content_rect(Rect::new(
            self.content.x + i32::from(cell % 4) * self.widget_column_step(),
            self.widgets_viewport().y + i32::from(cell / 4) * step - scroll,
            i32::from(span) * self.widget_column_step() - 12,
            i32::from(height) * step - 12,
        ))
    }
    pub fn widgets_viewport(&self) -> Rect {
        Rect::new(
            self.content.x,
            self.content.y + 90,
            self.content.w,
            self.content.h - 90,
        )
    }
    fn content_rect(&self, mut rect: Rect) -> Rect {
        if self.handedness.mirrored() {
            rect.x = self.content.x + self.content.w - (rect.x - self.content.x) - rect.w;
        }
        rect
    }
}
