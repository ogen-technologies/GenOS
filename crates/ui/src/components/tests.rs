//! Preserve the existing line breaks, UTF-8 truncation and 26.6 rounding while
//! eliminating repeated prefix measurement. Compare actual paint commands.
use crate::{
    Canvas, Font, Rect,
    components::{self, Text},
    typography::width,
};
use alloc::{vec, vec::Vec};
use core::fmt::Write;
use gen_graphics::{Command, SceneFrame};

fn reference_fitted(c: &mut Canvas<'_>, bounds: Rect, text: &str, font: Font) {
    if bounds.w <= 0 {
        return;
    }
    if width(text, font) <= bounds.w {
        c.text(bounds.x, bounds.y, text, font, 0xffffff);
        return;
    }
    let room = bounds.w - width("…", font);
    if room < 0 {
        return;
    }
    let end = text
        .char_indices()
        .map(|(i, _)| i)
        .take_while(|&i| width(&text[..i], font) <= room)
        .last()
        .unwrap_or(0);
    c.text(bounds.x, bounds.y, &text[..end], font, 0xffffff);
    c.text(
        bounds.x + width(&text[..end], font),
        bounds.y,
        "…",
        font,
        0xffffff,
    );
}

fn reference_paragraph(c: &mut Canvas<'_>, bounds: Rect, value: &str, font: Font) {
    let mut line = Text::default();
    let mut y = bounds.y;
    let height = font.height() + 3;
    let end = bounds.y.saturating_add(bounds.h);
    for word in value.split_whitespace() {
        if !line.as_str().is_empty() && width(line.as_str(), font) + width(word, font) > bounds.w {
            c.text(bounds.x, y, line.as_str(), font, 0xffffff);
            line = Text::default();
            y += height;
        }
        for ch in word.chars() {
            if y + height > end {
                return;
            }
            let mut bytes = [0; 4];
            let glyph = ch.encode_utf8(&mut bytes);
            if width(line.as_str(), font) + width(glyph, font) > bounds.w {
                c.text(bounds.x, y, line.as_str(), font, 0xffffff);
                line = Text::default();
                y += height;
                if y + height > end {
                    return;
                }
            }
            let _ = line.write_str(glyph);
        }
        let _ = line.write_str(" ");
    }
    if y + height <= end {
        c.text(bounds.x, y, line.as_str(), font, 0xffffff);
    }
}

fn commands(paint: impl FnOnce(&mut Canvas<'_>)) -> Vec<Command> {
    let mut arena = vec![Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 1);
    paint(&mut Canvas::recording(&mut frame, 2048, 2048).unwrap());
    frame.commands().unwrap().to_vec()
}

#[test]
fn labels_and_paragraphs_keep_their_exact_glyphs_and_positions() {
    let long = "œéW".repeat(120);
    for text in [
        "",
        "abc",
        "Été à Paris — confidentialité…",
        "12:34",
        "🔒 UTF-8 €\tœ\ntexte",
        &long,
    ] {
        for font in [
            Font::Small,
            Font::Caption,
            Font::Body,
            Font::Label,
            Font::Title,
            Font::Heading,
            Font::Hero,
            Font::Clock,
        ] {
            for w in [-1, 0, 1, 9, 20, 47, 119, 240, 720, 2000] {
                let bounds = Rect::new(7, 11, w, 960);
                assert_eq!(
                    commands(|c| components::fitted(
                        c, bounds.x, bounds.y, w, text, font, 0xffffff
                    )),
                    commands(|c| reference_fitted(c, bounds, text, font)),
                    "ellipsis {font:?} {w}"
                );
                assert_eq!(
                    commands(|c| components::paragraph(c, bounds, text, font, 0xffffff)),
                    commands(|c| reference_paragraph(c, bounds, text, font)),
                    "paragraph {font:?} {w}"
                );
            }
        }
    }
}
