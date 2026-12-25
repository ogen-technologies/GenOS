//! Reusable glass surfaces, buttons, toggles and bounded text formatting.
use crate::{
    Canvas, Font, Rect,
    icons::{self, Icon},
    materials::Material,
    theme::*,
    typography,
};
use core::fmt::{self, Write};
pub(crate) mod clock;
pub(crate) mod orbit;

/// Small directional cue; no surface, shadow, hit target or additional blur.
pub fn tag_chip(
    c: &mut Canvas<'_>,
    bounds: Rect,
    word: &str,
    removable: bool,
    pressed: bool,
    b: Option<crate::Backdrop<'_>>,
    contrast: bool,
) {
    use core::fmt::Write;
    Material::Control.paint(c, bounds, 18, b, contrast);
    if pressed {
        c.round_rect(bounds.inset(1), 17, MINT, 24);
    }
    let mut label = Text::default();
    let _ = write!(label, "#{word}");
    fitted(
        c,
        bounds.x + 12,
        bounds.y + (bounds.h - Font::Label.height()) / 2,
        bounds.w - if removable { 44 } else { 24 },
        label.as_str(),
        Font::Label,
        INK,
    );
    if removable {
        icons::draw(
            c,
            Icon::Close,
            bounds.x + bounds.w - 26,
            bounds.y + (bounds.h - 14) / 2,
            14,
            SECONDARY,
        );
    }
}

pub fn scroll_chevron(c: &mut Canvas<'_>, bounds: Rect, right: bool, contrast: bool) {
    let edge = if right {
        bounds.x + bounds.w - 1
    } else {
        bounds.x + 1
    };
    let tail = if right {
        bounds.x + 1
    } else {
        bounds.x + bounds.w - 1
    };
    let mid = (edge * 256, (bounds.y + bounds.h / 2) * 256);
    for y in [bounds.y + 1, bounds.y + bounds.h - 1] {
        c.stroke_line(
            (tail * 256, y * 256),
            mid,
            384,
            INK,
            if contrast { 230 } else { 120 },
        );
    }
}

/// Native corner grip, shared by resizable surfaces. Its rounded strokes use
/// the common clipped vector primitive, without another icon atlas or blur.
pub fn resize_handle(c: &mut Canvas<'_>, bounds: Rect, active: bool, contrast: bool) {
    let face = bounds.inset(9);
    Material::Control.paint(c, face, face.w / 2, None, contrast);
    let x = bounds.x + bounds.w / 2;
    let y = bounds.y + bounds.h / 2;
    let color = if active { MINT } else { INK };
    for (from, to) in [((-6, 6), (6, -6)), ((1, 7), (7, 1))] {
        c.stroke_line(
            ((x + from.0) * 256, (y + from.1) * 256),
            ((x + to.0) * 256, (y + to.1) * 256),
            448,
            color,
            if active { 255 } else { 200 },
        );
    }
}

/// Navigation uses layout::navigation for both placement and hit testing.
pub fn back_button(c: &mut Canvas<'_>, bounds: Rect, pressed: bool) {
    round_button(c, bounds, Icon::Back, SECONDARY, pressed);
}
#[cfg(test)]
mod tests;
pub struct Text {
    bytes: [u8; 160],
    len: usize,
}
impl Default for Text {
    fn default() -> Self {
        Self {
            bytes: [0; 160],
            len: 0,
        }
    }
}
impl Text {
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}
impl Write for Text {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        if value.len() > self.bytes.len() - self.len {
            return Err(fmt::Error);
        }
        self.bytes[self.len..self.len + value.len()].copy_from_slice(value.as_bytes());
        self.len += value.len();
        Ok(())
    }
}
pub fn label(c: &mut Canvas<'_>, x: i32, y: i32, args: fmt::Arguments<'_>, font: Font, color: u32) {
    let mut text = Text::default();
    let _ = text.write_fmt(args);
    c.text(x, y, text.as_str(), font, color);
}
pub fn glass(c: &mut Canvas<'_>, r: Rect, backdrop: crate::Backdrop<'_>, contrast: bool) {
    Material::Card.paint(c, r, 24, Some(backdrop), contrast);
}
/// Flat Gen-UIX card material; filtered pixels are supplied by the compositor.
pub fn flat_surface(
    c: &mut Canvas<'_>,
    r: Rect,
    radius: i32,
    backdrop: Option<crate::Backdrop<'_>>,
    contrast: bool,
    inset: bool,
) {
    (if inset {
        Material::Inset
    } else {
        Material::Card
    })
    .paint(c, r, radius, backdrop, contrast);
}
/// UTF-8 ellipsis, without allocation or changing the surrounding clipping scope.
pub fn fitted(c: &mut Canvas<'_>, x: i32, y: i32, width: i32, text: &str, font: Font, color: u32) {
    fitted_prepared(c, x, y, width, text, font, color, None);
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn fitted_prepared(
    c: &mut Canvas<'_>,
    x: i32,
    y: i32,
    width: i32,
    text: &str,
    font: Font,
    color: u32,
    plan: Option<&crate::application_cache::Metrics>,
) {
    if width <= 0 {
        return;
    }
    if plan.map_or_else(|| typography::width(text, font), |m| m.width(0, text.len())) <= width {
        c.text(x, y, text, font, color);
        return;
    }
    let room = width - crate::typography::width("…", font);
    if room < 0 {
        return;
    }
    let (prefix, advance) = plan.map_or_else(
        || typography::fitting_prefix(text, font, room),
        |m| {
            let (end, width) = m.prefix(room);
            (&text[..end], width)
        },
    );
    c.text(x, y, prefix, font, color);
    c.text(x + advance, y, "…", font, color);
}
pub fn centered_fitted(c: &mut Canvas<'_>, bounds: Rect, text: &str, font: Font, color: u32) {
    centered_prepared(c, bounds, text, font, color, None);
}
pub(crate) fn centered_prepared(
    c: &mut Canvas<'_>,
    bounds: Rect,
    text: &str,
    font: Font,
    color: u32,
    plan: Option<&crate::application_cache::Metrics>,
) {
    let clip = c.clip();
    c.clip_content(bounds);
    let width = plan
        .map_or_else(|| typography::width(text, font), |m| m.width(0, text.len()))
        .min(bounds.w);
    fitted_prepared(
        c,
        bounds.x + (bounds.w - width) / 2,
        bounds.y + (bounds.h - font.height()) / 2,
        bounds.w,
        text,
        font,
        color,
        plan,
    );
    c.set_clip(clip);
}
pub fn list_scrollbar(
    c: &mut Canvas<'_>,
    list: crate::layout::ListLayout,
    count: usize,
    offset: i32,
) {
    let max = list.max(count);
    if max == 0 {
        return;
    }
    let r = list.viewport;
    let height = (r.h * r.h / (r.h + max)).max(28);
    let y = r.y + (r.h - height) * offset.clamp(0, max) / max;
    c.round_rect(Rect::new(r.x + r.w + 5, y, 3, height), 1, SECONDARY, 120);
}
pub fn metric(c: &mut Canvas<'_>, bounds: Rect, value: fmt::Arguments<'_>, color: u32) {
    let mut text = Text::default();
    let _ = text.write_fmt(value);
    for font in [Font::Heading, Font::Title, Font::Body, Font::Small] {
        if crate::typography::width(text.as_str(), font) <= bounds.w && font.height() <= bounds.h {
            c.text(bounds.x, bounds.y, text.as_str(), font, color);
            return;
        }
    }
    c.text(bounds.x, bounds.y, "…", Font::Small, color);
}
/// The renderer and scroll geometry share exactly the same UTF-8 wrapping.
/// Slices borrow the source; explicit newlines and long words are preserved.
fn paragraph_lines(value: &str, width: i32, font: Font, mut line: impl FnMut(&str)) {
    if value.is_empty() || width <= 0 {
        return;
    }
    for paragraph in value.split('\n') {
        let mut remaining = paragraph.trim();
        if remaining.is_empty() {
            line("");
            continue;
        }
        while !remaining.is_empty() {
            let (prefix, _) = typography::fitting_prefix(remaining, font, width);
            let mut end = prefix.len();
            if end == 0 {
                end = remaining.chars().next().map_or(0, char::len_utf8);
            } else if end < remaining.len()
                && let Some((space, _)) =
                    prefix.char_indices().rev().find(|(_, c)| c.is_whitespace())
                && space != 0
            {
                end = space;
            }
            line(remaining[..end].trim_end());
            remaining = remaining[end..].trim_start();
        }
    }
}
pub fn flow_text_height(value: &str, width: i32, font: Font) -> i32 {
    let mut lines = 0i32;
    paragraph_lines(value, width, font, |_| lines = lines.saturating_add(1));
    lines.saturating_mul(font.height() + 3)
}
pub fn flow_text(c: &mut Canvas<'_>, bounds: Rect, value: &str, font: Font, color: u32) {
    let mut y = bounds.y;
    let height = font.height() + 3;
    let end = bounds.y.saturating_add(bounds.h);
    paragraph_lines(value, bounds.w, font, |line| {
        if y.saturating_add(height) <= end
            && y.saturating_add(height) > c.clip().y
            && y < c.clip().y + c.clip().h
        {
            c.text(bounds.x, y, line, font, color);
        }
        y = y.saturating_add(height);
    });
}
/// Bounded multiline input with the application's shared line/caret geometry.
pub fn text_editor(
    c: &mut Canvas<'_>,
    bounds: Rect,
    value: &str,
    cursor: usize,
    caret_visible: bool,
    placeholder: &str,
) {
    let clip = c.clip();
    c.clip_content(bounds);
    let (cx, cy) = crate::layout::application::caret(value, cursor, bounds.w);
    let offset = (cy + Font::Body.height() - bounds.h).max(0);
    if value.is_empty() {
        fitted(
            c,
            bounds.x,
            bounds.y,
            bounds.w,
            placeholder,
            Font::Body,
            MUTED,
        );
    } else {
        let mut start = 0;
        let mut y = bounds.y - offset;
        while start < value.len() {
            let end =
                start + crate::layout::application::line_end(&value[start..], bounds.w, Font::Body);
            if end == start {
                break;
            }
            c.text(bounds.x, y, &value[start..end], Font::Body, INK);
            start = end;
            y += Font::Body.height() + 8;
        }
    }
    if caret_visible {
        c.round_rect(
            Rect::new(
                bounds.x + cx,
                bounds.y + cy - offset,
                2,
                Font::Body.height(),
            ),
            0,
            MINT,
            255,
        );
    }
    c.set_clip(clip);
}
pub fn paragraph(c: &mut Canvas<'_>, bounds: Rect, value: &str, font: Font, color: u32) {
    let mut line = Text::default();
    let mut advance = 0i32;
    let mut y = bounds.y;
    let height = font.height() + 3;
    let end = bounds.y.saturating_add(bounds.h);
    for word in value.split_whitespace() {
        if !line.as_str().is_empty()
            && typography::pixels(advance) + typography::width(word, font) > bounds.w
        {
            c.text(bounds.x, y, line.as_str(), font, color);
            line = Text::default();
            advance = 0;
            y += height;
        }
        for ch in word.chars() {
            if y + height > end {
                return;
            }
            let mut bytes = [0; 4];
            let glyph = ch.encode_utf8(&mut bytes);
            let step = typography::glyph(font, ch).5;
            if typography::pixels(advance) + typography::pixels(step) > bounds.w {
                c.text(bounds.x, y, line.as_str(), font, color);
                line = Text::default();
                advance = 0;
                y += height;
                if y + height > end {
                    return;
                }
            }
            if line.write_str(glyph).is_ok() {
                advance = advance.saturating_add(step);
            }
        }
        if line.write_str(" ").is_ok() {
            advance = advance.saturating_add(typography::glyph(font, ' ').5);
        }
    }
    if y + height <= end {
        c.text(bounds.x, y, line.as_str(), font, color);
    }
}
pub fn toggle(c: &mut Canvas<'_>, x: i32, y: i32, on: bool, accent: u32) {
    if crate::layout::desktop::ENABLED {
        c.round_rect(
            Rect::new(x, y, 44, 24),
            12,
            if on { accent } else { SECONDARY },
            if on { 220 } else { 70 },
        );
        c.circle(
            x + if on { 32 } else { 12 },
            y + 12,
            8,
            if on { DEEP } else { INK },
            255,
        );
        return;
    }
    c.circle(
        x + 23,
        y + 13,
        19,
        if on { accent } else { MUTED },
        if on { 100 } else { 30 },
    );
    c.circle(x + 23, y + 13, 12, if on { accent } else { DEEP }, 255);
    if on {
        icons::draw(c, Icon::Check, x + 14, y + 4, 18, DEEP);
    }
}
pub fn round_button(c: &mut Canvas<'_>, r: Rect, icon: Icon, color: u32, active: bool) {
    Material::Control.paint(c, r, r.w / 2, None, false);
    if active {
        c.round_rect(r.inset(1), r.w / 2 - 1, color, 24);
    }
    let size = r.w / 2;
    icons::draw(
        c,
        icon,
        r.x + (r.w - size) / 2,
        r.y + (r.h - size) / 2,
        size,
        color,
    );
}

/// Native input-method glyph, shared by trusted desktop input surfaces.
pub fn keyboard_icon(c: &mut Canvas<'_>, r: Rect, color: u32) {
    c.line(r.x + 1, r.y, r.x + r.w - 1, r.y, color, 230);
    c.line(r.x, r.y + 1, r.x, r.y + r.h - 1, color, 230);
    c.line(r.x + 1, r.y + r.h, r.x + r.w - 1, r.y + r.h, color, 230);
    c.line(r.x + r.w, r.y + 1, r.x + r.w, r.y + r.h - 1, color, 230);
    for row in 0..2 {
        for column in 0..5 {
            c.round_rect(
                Rect::new(r.x + 3 + column * 3, r.y + 3 + row * 4, 2, 2),
                0,
                color,
                230,
            );
        }
    }
    c.round_rect(Rect::new(r.x + 5, r.y + 12, r.w - 10, 1), 0, color, 230);
}

#[cfg(test)]
mod paragraph_tests {
    use super::*;
    #[test]
    fn layout_and_render_share_wrapping_and_explicit_linebreaks_without_buffers() {
        assert_eq!(flow_text_height("", 300, Font::Body), 0);
        assert_eq!(
            flow_text_height("a\nb\n", 300, Font::Body),
            3 * (Font::Body.height() + 3)
        );
        let value = "Éléments d’une conversation\n\navec un mottrèslongetdescaractères";
        let mut chars = 0;
        paragraph_lines(value, 73, Font::Body, |line| {
            assert!(typography::width(line, Font::Body) <= 73);
            chars += line.chars().filter(|c| !c.is_whitespace()).count();
        });
        assert_eq!(chars, value.chars().filter(|c| !c.is_whitespace()).count());
        assert!(flow_text_height(value, 73, Font::Body) > flow_text_height(value, 300, Font::Body));
    }
}
