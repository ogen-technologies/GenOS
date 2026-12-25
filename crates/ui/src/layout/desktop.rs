//! Desktop proportions, selected by the admitted layout rather than pixel size.
//! These are public geometries only; mobile/tablet keep their original anchors.
use crate::Rect;

pub const ENABLED: bool = matches!(
    gen_hal::display::ACTIVE.layout,
    gen_hal::display::Layout::Desktop
);
pub const FORM_OFFSET_X: i32 = if ENABLED {
    (crate::WIDTH as i32 - 480) / 2
} else {
    0
};
pub const BODY_WIDTH: i32 = if ENABLED { 680 } else { 432 };
pub const BODY_LEFT: i32 = if ENABLED {
    (crate::WIDTH as i32 - BODY_WIDTH) / 2
} else {
    24
};

/// Canonical security tools retain their shape and reading order.
pub const fn form(rect: Rect) -> Rect {
    Rect::new(rect.x + FORM_OFFSET_X, rect.y, rect.w, rect.h)
}

/// Center a readable desktop column inside the available workspace.
pub fn column(mut area: Rect, maximum: i32) -> Rect {
    if ENABLED && area.w > maximum {
        area.x += (area.w - maximum) / 2;
        area.w = maximum;
    }
    area
}

pub const fn body(y: i32, height: i32) -> Rect {
    Rect::new(BODY_LEFT, y, BODY_WIDTH, height)
}

/// Start a new desktop window at a readable size; restoring an existing one
/// never passes through this policy and retains the user's own geometry.
pub fn initial_window(
    work: gen_desktop::windows::Bounds,
    ordinal: u8,
) -> gen_desktop::windows::Bounds {
    let width = (work.width - 24).clamp(240, 800);
    let height = (work.height - 24).clamp(220, 600);
    let stagger = i32::from(ordinal) * 16;
    gen_desktop::windows::Bounds::new(
        work.x + (work.width - width) / 2 + stagger,
        work.y + (work.height - height) / 2 + stagger,
        width,
        height,
    )
    .fit(work)
}

pub const fn work() -> Rect {
    let b = gen_desktop::windows::desktop_work_area(crate::WIDTH as i32, crate::HEIGHT as i32);
    Rect::new(b.x, b.y, b.width, b.height)
}
/// One public pose for the entire header input. Clock, glyph, text and actions
/// share the same progress and never sample the previous presented frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeaderSearch {
    pub clock: Rect,
    pub field: Rect,
    pub icon: Rect,
    pub text: Rect,
    pub keyboard: Rect,
    pub close: Rect,
    pub progress: i32,
}
impl HeaderSearch {
    pub fn new(progress: i32, controls: i32) -> Self {
        let p = progress.clamp(0, 1024);
        let width = crate::launcher_space::mix(36, (crate::WIDTH as i32 - 640).clamp(160, 320), p);
        let left = (crate::WIDTH as i32 - (100 + width)) / 2 + 92;
        // Compact PC layouts reserve the moving right header extension too.
        let right = overview_surface(controls).x - 16;
        let field = Rect::new(left.min(right - width).max(254), 6, width, 36);
        let padding = crate::launcher_space::mix(8, 12, p);
        Self {
            clock: Rect::new(field.x - 100, 14, 88, 20),
            field,
            icon: Rect::new(field.x + padding, field.y + 8, 20, 20),
            text: Rect::new(
                field.x + 40,
                field.y + (36 - crate::Font::Body.height()) / 2,
                (field.w - 120).max(0),
                crate::Font::Body.height(),
            ),
            keyboard: Rect::new(field.x + field.w - 72, field.y, 36, 36),
            close: Rect::new(field.x + field.w - 36, field.y, 36, 36),
            progress: p,
        }
    }
    /// Keep both trailing actions hidden until they fit beside the loupe.
    pub fn details_alpha(self) -> u8 {
        (crate::navigation::reveal(self.field.w, 128, 160) * 255 / 1024) as u8
    }
}
pub fn header_search() -> Rect {
    HeaderSearch::new(0, 0).field
}
pub fn overview_controls() -> Rect {
    let w = work();
    let width = (w.w / 3).clamp(360, 432);
    Rect::new(
        crate::WIDTH as i32 - width + 20,
        crate::layout::HEADER_HEIGHT + 12,
        width - 40,
        w.y + w.h - crate::layout::HEADER_HEIGHT - 28,
    )
}
/// The right header opens into one continuous surface. Pure geometry shares
/// Controls' reversible extent; there is no second animation or retained image.
pub fn overview_surface(progress: i32) -> Rect {
    let p = progress.clamp(0, 1024);
    let controls = overview_controls();
    crate::launcher_space::morph(
        Rect::new(
            crate::WIDTH as i32 - 212,
            0,
            212,
            crate::layout::HEADER_HEIGHT,
        ),
        Rect::new(controls.x - 20, 0, controls.w + 40, work().y + work().h),
        p,
    )
}
pub fn overview_widgets() -> Rect {
    let w = work();
    let controls = overview_controls();
    column(
        Rect::new(w.x + 16, w.y + 12, controls.x - w.x - 56, w.h - 24),
        1120,
    )
}
pub fn applications() -> Rect {
    let mut r = work().inset(16);
    let width = r.w.min(960);
    r.x += r.w - width;
    r.w = width;
    r
}
pub(crate) fn launcher(ui: &crate::UiState, now: u64) -> crate::launcher_space::LauncherLayout {
    let overview = ui.modal() == Some(crate::Modal::Controls);
    let position = if overview {
        0
    } else if ui.screen() == crate::Screen::Applications || ui.desktop_apps_extent(now) > 0 {
        2048
    } else {
        1024
    };
    let mut l =
        crate::launcher_space::LauncherLayout::new(position, 0).with_handedness(ui.handedness());
    l.content = if overview {
        overview_widgets()
    } else {
        let mut r = applications();
        let shelves = ui
            .desktop()
            .orbit()
            .children(None)
            .into_iter()
            .flatten()
            .flatten()
            .any(|i| matches!(i, gen_desktop::orbit::Item::Category(_)));
        if !ui.editing() && !shelves {
            r.h = r.h.min(
                108 * (ui.app_count() + usize::from(ui.terminal_listed()))
                    .div_ceil(crate::layout::APP_COLUMNS)
                    .clamp(1, 3) as i32
                    + 112,
            );
        }
        r
    };
    if overview {
        l.content.y -= 20 * (1024 - ui.progress(now) as i32) / 1024;
    } else if ui.desktop_apps_extent(now) > 0
        && ui.navigation_spec().animation == crate::navigation::Animation::Slide
    {
        let distance = crate::WIDTH as i32 - (applications().x - 16);
        l.content.x += distance * (1024 - ui.desktop_apps_extent(now)) / 1024;
    }
    let header = ui.desktop_header_search(now);
    l.search = header.field;
    l.clock = header.clock;
    l.search_progress = header.progress;
    l
}

pub fn keyboard_button() -> Rect {
    Rect::new(crate::WIDTH as i32 - 240, 6, 36, 36)
}
