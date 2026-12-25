//! A single transient visual snapshot, independent of key capture and editing.
use crate::Rect;

pub const PREVIEW_FADE_MS: u64 = 450;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyPreview {
    pub character: char,
    pub rect: Rect,
    pub opacity: u8,
}
impl KeyPreview {
    pub(super) fn held(character: char, key: Rect) -> Self {
        Self {
            character,
            rect: super::layout::preview(key),
            opacity: 255,
        }
    }
}

pub(super) struct ReleasedPreview {
    snapshot: KeyPreview,
    started: u64,
}
impl ReleasedPreview {
    pub(super) fn new(character: char, key: Rect, now: u64) -> Self {
        Self {
            snapshot: KeyPreview::held(character, key),
            started: now,
        }
    }
    pub(super) fn active(&self, now: u64) -> bool {
        now.saturating_sub(self.started) < PREVIEW_FADE_MS
    }
    pub(super) fn final_frame(&self, now: u64, last: u64) -> bool {
        self.active(last) && !self.active(now)
    }
    pub(super) fn sample(&self, now: u64) -> Option<KeyPreview> {
        let elapsed = now.saturating_sub(self.started);
        if elapsed >= PREVIEW_FADE_MS {
            return None;
        }
        let remaining = PREVIEW_FADE_MS - elapsed;
        // Reverse smoothstep: continuous start/end, bounded integer arithmetic.
        // Round up so the final clearing frame, at 450 ms, owns disappearance.
        let opacity = (remaining * remaining * (PREVIEW_FADE_MS + 2 * elapsed) * 255)
            .div_ceil(PREVIEW_FADE_MS.pow(3)) as u8;
        Some(KeyPreview {
            opacity,
            ..self.snapshot
        })
    }
}
