//! One bounded projection for the animated search control and its results.
//! Rendering, hit testing, caret positioning and launch origins borrow it.
use crate::{
    Font, Rect, keyboard,
    launcher_space::{LauncherLayout, mix, morph},
    layout,
};
use gen_desktop::{
    Handedness, catalog::AppId, data::Field, orbit::FolderId, search::SearchContext,
};

pub const RESULT_CAPACITY: usize = gen_app_contract::APP_CAPACITY + gen_desktop::widgets::CAPACITY;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalTarget {
    Application(AppId),
    Folder(FolderId),
    Widget {
        index: u8,
        field: Field,
    },
    Contact {
        tab: gen_app_contract::communication::Tab,
        id: gen_app_contract::communication::ContactId,
    },
    Draft,
    Dial,
}

/// Captured on pointer-down. Revision and target must still agree on release.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection {
    pub target: LocalTarget,
    pub revision: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TagScope {
    Search,
    Editor,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TagSelection {
    pub reference: gen_desktop::widgets::tags::Reference,
    pub scope: TagScope,
    pub revision: u64,
    pub desktop: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchLayout {
    pub field: Rect,
    pub icon: Rect,
    pub text: Rect,
    pub close: Rect,
    pub results: Rect,
    pub progress: i32,
    pub expansion: i32,
    pub scroll: i32,
    pub handedness: Handedness,
    pub widget_results: bool,
}

impl SearchLayout {
    pub fn new(context: SearchContext, origin: Rect, progress: i32) -> Self {
        let position = match context {
            SearchContext::Widgets => 0,
            SearchContext::Applications(_) => 2048,
            _ => 1024,
        };
        let launcher = LauncherLayout::new(position, 0)
            .with_communication(if matches!(context, SearchContext::Communication(_)) {
                1024
            } else {
                0
            })
            .with_search_insertion(progress);
        Self::for_launcher(context, origin, progress, launcher)
    }
    pub fn for_launcher(
        context: SearchContext,
        origin: Rect,
        progress: i32,
        launcher: LauncherLayout,
    ) -> Self {
        let progress = progress.clamp(0, 1024);
        if layout::desktop::ENABLED {
            return Self::for_desktop(
                context,
                layout::desktop::HeaderSearch::new(progress, 0),
                launcher,
            );
        }
        let target = match context {
            SearchContext::Home => Rect::new(36, origin.y + (origin.h - 60) / 2, 408, 60),
            _ => launcher.search_slot(),
        };
        let expansion = if context == SearchContext::Home {
            progress
        } else {
            (progress * 2 - 1024).clamp(0, 1024)
        };
        let field = if context == SearchContext::Home {
            morph(origin, target, progress)
        } else {
            // First reserve the row and travel inside the rail. Expanding only
            // after that reservation keeps every intermediate clear of titles.
            let aligned = Rect::new(origin.x, target.y, origin.w, origin.h);
            morph(
                morph(origin, aligned, (progress * 2).min(1024)),
                target,
                expansion,
            )
        };
        let mirrored = launcher.handedness.mirrored();
        let edge = if mirrored {
            field.x + field.w - 34
        } else {
            field.x + 14
        };
        let icon_size = mix(launcher.search_icon().w, 20, expansion);
        let icon = Rect::new(
            mix(field.x + (field.w - icon_size) / 2, edge, expansion),
            field.y + (field.h - icon_size) / 2,
            icon_size,
            icon_size,
        );
        let text = Rect::new(
            field.x + if mirrored { 56 } else { 50 },
            field.y + (field.h - Font::Body.height()) / 2,
            (field.w - 106).max(0),
            Font::Body.height(),
        );
        let close = Rect::new(
            if mirrored {
                field.x + 8
            } else {
                field.x + field.w - 48
            },
            field.y + (field.h - 40) / 2,
            40,
            40,
        );
        let results = match context {
            SearchContext::Home => Rect::new(36, 216, 408, (target.y - 234).max(0)),
            SearchContext::Communication(_) => Rect::new(
                target.x,
                launcher.communication_body().y + 6,
                target.w,
                (keyboard::layout::PANEL.y - launcher.communication_body().y - 18).max(0),
            ),
            _ => Rect::new(
                target.x,
                launcher.content.y + 90,
                target.w,
                (keyboard::layout::PANEL.y - launcher.content.y - 102).max(0),
            ),
        };
        Self {
            field,
            icon,
            text,
            close,
            results,
            progress,
            expansion,
            scroll: 0,
            handedness: launcher.handedness,
            widget_results: context == SearchContext::Widgets,
        }
    }

    pub(crate) fn for_desktop(
        context: SearchContext,
        header: layout::desktop::HeaderSearch,
        launcher: LauncherLayout,
    ) -> Self {
        let area = if context == SearchContext::Widgets {
            layout::desktop::overview_widgets()
        } else {
            layout::desktop::applications()
        };
        Self {
            field: header.field,
            icon: header.icon,
            text: header.text,
            close: header.close,
            results: Rect::new(area.x, area.y + 52, area.w, area.h - 52),
            progress: header.progress,
            expansion: header.progress,
            scroll: 0,
            handedness: launcher.handedness,
            widget_results: context == SearchContext::Widgets,
        }
    }

    pub fn with_scroll(mut self, scroll: i32) -> Self {
        self.scroll = scroll;
        self
    }
    pub fn with_result_bottom(mut self, bottom: i32) -> Self {
        if self.widget_results {
            self.results.h = (bottom - self.results.y).max(0);
        }
        self
    }

    pub fn max_scroll(self, count: usize) -> i32 {
        (count.div_ceil(self.columns()) as i32 * self.row_height() - self.results.h).max(0)
    }

    fn columns(self) -> usize {
        if self.widget_results { 2 } else { 3 }
    }
    fn row_height(self) -> i32 {
        if self.widget_results { 160 } else { 104 }
    }
    pub fn tag_completion(self, index: usize) -> Rect {
        let column = if self.handedness.mirrored() {
            1 - index % 2
        } else {
            index % 2
        };
        let w = (self.field.w - 8) / 2;
        Rect::new(
            self.field.x + column as i32 * (w + 8),
            self.field.y + self.field.h + 8 + index as i32 / 2 * 48,
            w,
            44,
        )
    }

    pub fn visible_results(self, count: usize) -> core::ops::Range<usize> {
        let first = (self.scroll.max(0) / self.row_height()) as usize * self.columns();
        let end = ((self.scroll.max(0) + self.results.h.max(0)) as usize)
            .div_ceil(self.row_height() as usize)
            * self.columns();
        first.min(count)..end.min(count)
    }

    pub fn result(self, index: usize, count: usize) -> Rect {
        let grid = self.columns() as i32;
        let columns = count.clamp(1, self.columns()) as i32;
        let width = (self.results.w / grid).min(if self.widget_results { 204 } else { 136 });
        let column = if self.handedness.mirrored() {
            columns - 1 - index as i32 % grid
        } else {
            index as i32 % grid
        };
        Rect::new(
            self.results.x + (self.results.w - columns * width) / 2 + column * width,
            self.results.y + index as i32 / grid * self.row_height() - self.scroll,
            width,
            self.row_height() - 2,
        )
    }

    pub fn suggestion(self, index: usize) -> Rect {
        Rect::new(
            self.results.x,
            self.results.y + index as i32 * 48,
            self.results.w,
            48,
        )
    }

    pub fn owns(self, x: i32, y: i32) -> bool {
        self.field.contains(x, y) || self.results.contains(x, y)
    }

    pub fn clip(self) -> Rect {
        layout::CONTENT
    }
}
