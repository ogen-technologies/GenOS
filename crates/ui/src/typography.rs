//! Pre-rasterized A8 glyphs. Unicode labels, fractional advances, no font parser
//! or allocation in the OS. Assets and OFL notice are shipped with the project.
mod atlas {
    include!("../assets/type.rs");
}
pub(crate) const ALPHA: &[u8] = include_bytes!("../assets/type.a8");
pub const LICENSE: &str = include_str!("../assets/OFL.txt");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Font {
    Small,
    Caption,
    Body,
    Label,
    Title,
    Heading,
    Hero,
    Clock,
}
impl Font {
    pub fn ascent(self) -> i32 {
        atlas::METRICS[self as usize].0
    }
    pub fn height(self) -> i32 {
        atlas::METRICS[self as usize].1
    }
}
// Generated at compile time from the same atlas: no assumptions about glyph
// order, no runtime initialization, and the exact Unicode fallback is retained.
const fn latin_table(chars: &[u32], fallback: u32) -> [u16; 256] {
    let mut missing = 0;
    let mut i = 0;
    while i < chars.len() {
        assert!(i <= u16::MAX as usize);
        if chars[i] == fallback {
            missing = i as u16;
        }
        i += 1;
    }
    let mut table = [missing; 256];
    i = 0;
    while i < chars.len() {
        if chars[i] < 256 {
            table[chars[i] as usize] = i as u16;
        }
        i += 1;
    }
    table
}
const LATIN: [u16; 256] = latin_table(atlas::CHARACTERS, b'?' as u32);
const CLOCK: [u16; 256] = latin_table(atlas::CLOCK_CHARACTERS, atlas::CLOCK_CHARACTERS[0]);

pub(crate) fn glyph_index(font: Font, character: char) -> usize {
    let code = character as usize;
    let index = if font == Font::Clock {
        CLOCK.get(code).copied().map_or_else(
            || {
                atlas::CLOCK_CHARACTERS
                    .binary_search(&(character as u32))
                    .unwrap_or(0)
            },
            usize::from,
        )
    } else {
        LATIN.get(code).copied().map_or_else(
            || {
                atlas::CHARACTERS
                    .binary_search(&(character as u32))
                    .unwrap_or(usize::from(LATIN[b'?' as usize]))
            },
            usize::from,
        )
    };
    font as usize * atlas::CHARACTERS.len() + index
}
pub(crate) fn glyph_at(index: usize) -> (usize, usize, usize, i32, i32, i32) {
    atlas::GLYPHS[index]
}
pub(crate) fn glyph(font: Font, character: char) -> (usize, usize, usize, i32, i32, i32) {
    glyph_at(glyph_index(font, character))
}

pub fn width(text: &str, font: Font) -> i32 {
    let mut advance = 0i32;
    for c in text.chars() {
        advance = advance.saturating_add(glyph(font, c).5);
    }
    pixels(advance)
}

/// Round only the accumulated 26.6 advance, never individual glyphs.
pub(crate) fn pixels(advance: i32) -> i32 {
    advance.saturating_add(63) / 64
}

pub(crate) fn fitting_prefix(text: &str, font: Font, room: i32) -> (&str, i32) {
    let mut advance = 0i32;
    for (index, ch) in text.char_indices() {
        let next = advance.saturating_add(glyph(font, ch).5);
        if pixels(next) > room {
            return (&text[..index], pixels(advance));
        }
        advance = next;
    }
    (text, pixels(advance))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_lookup_preserves_atlas_identity_and_unicode_fallbacks() {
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
            let chars = if font == Font::Clock {
                atlas::CLOCK_CHARACTERS
            } else {
                atlas::CHARACTERS
            };
            let fallback = if font == Font::Clock {
                0
            } else {
                chars.binary_search(&(b'?' as u32)).unwrap()
            };
            for code in (0..=1024)
                .chain(atlas::CHARACTERS.iter().copied())
                .chain([0x1f512, 0x10ffff])
            {
                let ch = char::from_u32(code).unwrap();
                let expected = font as usize * atlas::CHARACTERS.len()
                    + chars.binary_search(&code).unwrap_or(fallback);
                assert_eq!(glyph_index(font, ch), expected, "{font:?} {ch:?}");
            }
        }
    }
}
