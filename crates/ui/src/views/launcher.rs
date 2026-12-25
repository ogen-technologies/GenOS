use super::*;
pub(super) fn app_label(c: &mut Canvas<'_>, bounds: Rect, name: &str) {
    let line = Rect::new(bounds.x, bounds.y, bounds.w, Font::Caption.height());
    if crate::typography::width(name, Font::Caption) <= bounds.w {
        centered_fitted(c, line, name, Font::Caption, INK);
    } else {
        // Two centered lines within the existing cell; the final line elides
        // oversized names without drawing into the next app or row.
        let fitting = name
            .char_indices()
            .map(|(i, _)| i)
            .take_while(|&i| crate::typography::width(&name[..i], Font::Caption) <= bounds.w)
            .last()
            .unwrap_or(0);
        let end = name[..fitting]
            .rfind(char::is_whitespace)
            .filter(|&i| i > 0)
            .unwrap_or(fitting);
        centered_fitted(c, line, name[..end].trim_end(), Font::Caption, INK);
        centered_fitted(
            c,
            Rect::new(bounds.x, bounds.y + line.h, bounds.w, bounds.h - line.h),
            name[end..].trim_start(),
            Font::Caption,
            INK,
        );
    }
}
