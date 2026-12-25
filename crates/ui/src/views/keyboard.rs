//! Bottom-anchored input surface; geometry is shared with the input method.
use super::*;
use crate::keyboard::{Key, Layer, LetterCase, layout as keys};

pub(crate) fn keyboard(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    on_surface(c, ui, now, Some(b));
}

/// Native windows inherit their neutral canvas; launcher and modal keyboards
/// retain the host's prepared glass source. No new snapshot or blur is needed.
pub(crate) fn on_surface(
    c: &mut Canvas<'_>,
    ui: &UiState,
    now: u64,
    backdrop: Option<crate::Backdrop<'_>>,
) {
    let keyboard = &ui.keyboard;
    let progress = keyboard.progress(now);
    if progress == 0 {
        return;
    }
    let original = (c.clip(), c.offset_x, c.offset_y, c.opacity);
    c.offset_y = original.2 + keyboard.offset(now);
    c.opacity = (i32::from(original.3) * progress / 1024) as u8;
    c.set_clip(original.0.intersection(Rect::new(
        keys::PANEL.x,
        keys::PANEL.y + c.offset_y,
        480,
        keys::PANEL.h,
    )));
    Material::Keyboard.paint(
        c,
        Rect::new(
            keys::PANEL.x,
            keys::PANEL.y,
            480,
            keys::PANEL.h + if layout::desktop::ENABLED { 0 } else { 32 },
        ),
        28,
        backdrop,
        ui.high_contrast,
    );
    // Describe the input layout, not the UI language: they can differ.
    let sensitive = keyboard.context().sensitive;
    if sensitive {
        icons::draw(
            c,
            Icon::Lock,
            keys::PANEL.x + 20,
            keys::PANEL.y + 16,
            16,
            MINT,
        );
    }
    c.text(
        keys::PANEL.x + if sensitive { 44 } else { 22 },
        keys::PANEL.y + 20,
        match keyboard.context().kind {
            crate::keyboard::InputKind::Hex => "0–9 · A–F",
            crate::keyboard::InputKind::Digits => "0–9",
            crate::keyboard::InputKind::Text => match keyboard.layer() {
                Layer::Letters => match keyboard.layout {
                    gen_system::locale::KeyboardLayout::Azerty => "AZERTY",
                    gen_system::locale::KeyboardLayout::Qwerty => "QWERTY",
                },
                Layer::Numbers => "123",
                Layer::Symbols => ui.tr("SYMBOLES"),
            },
        },
        Font::Small,
        SECONDARY,
    );
    if keyboard.context().kind == crate::keyboard::InputKind::Text
        && keyboard.layer() == Layer::Letters
    {
        c.text(
            keys::PANEL.x + if sensitive { 112 } else { 90 },
            keys::PANEL.y + 20,
            if keyboard.letter_case() == LetterCase::Lower {
                "abc"
            } else {
                "ABC"
            },
            Font::Small,
            if keyboard.letter_case() == LetterCase::Lower {
                MUTED
            } else {
                MINT
            },
        );
    }
    for index in 0..keys::KEY_COUNT {
        let Some((key, cell)) = keyboard.key_at(index) else {
            continue;
        };
        let lit = keyboard.highlight(cell, now);
        let toolbar = index >= keys::KEY_COUNT - keys::TOOL_COUNT;
        let cap = keys::keycap(key, cell);
        let r = cap.bounds;
        let active = key == Key::Shift
            && keyboard.letter_case() != LetterCase::Lower
            && keyboard.layer() == Layer::Letters;
        let submit = key == Key::Submit && ui.keyboard_submit_enabled();
        if !toolbar || lit > 0 {
            let opacity = c.opacity;
            if toolbar {
                c.opacity = (u16::from(opacity) * u16::from(lit) / 255) as u8;
            }
            Material::Key.paint(c, r, cap.radius, None, ui.high_contrast);
            c.opacity = opacity;
            if active {
                c.round_rect(r.inset(1), cap.radius - 1, INK, 235);
            } else if lit > 0 || submit {
                c.round_rect(
                    r.inset(1),
                    cap.radius - 1,
                    INK,
                    // Continuous release feedback, with a stable silhouette.
                    (if submit { 18 } else { 0 }) + lit / 4,
                );
            }
        }
        let foreground = if active {
            DEEP
        } else {
            let idle = if submit {
                MINT
            } else if key == Key::Submit {
                MUTED
            } else if toolbar {
                SECONDARY
            } else {
                INK
            };
            crate::raster::blend(idle, MINT, lit)
        };
        let glyph = |c: &mut Canvas<'_>, icon| {
            icons::draw(
                c,
                icon,
                r.x + (r.w - 22) / 2,
                r.y + (r.h - 22) / 2,
                22,
                foreground,
            )
        };
        match key {
            Key::Character(ch) => {
                let mut bytes = [0; 4];
                c.centered(
                    r,
                    keyboard.character(ch).encode_utf8(&mut bytes),
                    Font::Title,
                    foreground,
                );
            }
            Key::Space => {
                c.centered(
                    r,
                    if keyboard.scrubbing() {
                        ui.tr("Curseur")
                    } else {
                        ui.tr("espace")
                    },
                    Font::Caption,
                    if keyboard.scrubbing() {
                        MINT
                    } else {
                        SECONDARY
                    },
                );
                if keyboard.scrubbing() {
                    icons::draw(c, Icon::Back, r.x + 14, r.y + (r.h - 16) / 2, 16, MINT);
                    icons::draw(
                        c,
                        Icon::Arrow,
                        r.x + r.w - 30,
                        r.y + (r.h - 16) / 2,
                        16,
                        MINT,
                    );
                }
                c.round_rect(
                    Rect::new(r.x + r.w / 2 - 20, r.y + r.h - 7, 40, 2),
                    1,
                    if keyboard.scrubbing() {
                        MINT
                    } else {
                        SECONDARY
                    },
                    if keyboard.scrubbing() { 200 } else { 70 },
                );
            }
            Key::Shift if keyboard.layer() != Layer::Letters => c.centered(
                r,
                if keyboard.layer() == Layer::Numbers {
                    "#+="
                } else {
                    "123"
                },
                Font::Caption,
                foreground,
            ),
            Key::Shift => {
                glyph(c, Icon::Shift);
                if keyboard.letter_case() == LetterCase::Caps {
                    c.round_rect(
                        Rect::new(r.x + r.w / 2 - 7, r.y + r.h - 7, 14, 2),
                        1,
                        foreground,
                        255,
                    );
                }
            }
            Key::Backspace => glyph(c, Icon::Backspace),
            Key::Layer => c.centered(
                r,
                if keyboard.layer() == Layer::Letters {
                    "?123"
                } else {
                    "ABC"
                },
                Font::Caption,
                foreground,
            ),
            Key::Submit => glyph(
                c,
                if ui.modal == Some(Modal::Unlock) {
                    Icon::Arrow
                } else if ui.search_active() {
                    Icon::Search
                } else {
                    Icon::Check
                },
            ),
            Key::Left => glyph(c, Icon::Back),
            Key::Right => glyph(c, Icon::Arrow),
            Key::Clear => glyph(c, Icon::Trash),
            Key::Hide => glyph(c, Icon::Down),
        }
    }
    // The released preview is visual only and never keeps pointer capture.
    c.set_clip(original.0.intersection(layout::CONTENT));
    if let Some(menu) = keyboard.accents() {
        Material::Overlay.paint(
            c,
            menu.rect,
            keys::PREVIEW_RADIUS,
            backdrop,
            ui.high_contrast,
        );
        for (i, ch) in keys::accents(menu.base).chars().enumerate() {
            let r = keys::accent_cell(menu.rect, i);
            let selected = menu.selected == Some(i);
            if selected {
                c.round_rect(r, keys::KEY_RADIUS, INK, 235);
            }
            let mut bytes = [0; 4];
            c.centered(
                r,
                keyboard.character(ch).encode_utf8(&mut bytes),
                Font::Title,
                if selected { DEEP } else { INK },
            );
        }
    } else if ui.modal != Some(Modal::Unlock)
        && let Some(preview) = keyboard.preview(now)
    {
        c.opacity = (u16::from(c.opacity) * u16::from(preview.opacity) / 255) as u8;
        let r = preview.rect;
        crate::materials::key_preview(c, r, keys::PREVIEW_RADIUS);
        let mut bytes = [0; 4];
        c.centered(
            r,
            preview.character.encode_utf8(&mut bytes),
            Font::Heading,
            DEEP,
        );
    }
    c.offset_x = original.1;
    c.offset_y = original.2;
    c.opacity = original.3;
    c.set_clip(original.0);
}
