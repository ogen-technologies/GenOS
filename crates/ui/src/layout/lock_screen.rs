use super::desktop::form;
use crate::{Rect, launcher_space::morph};
use gen_system::credential::Method;
pub const OPEN: Rect = form(Rect::new(196, crate::HEIGHT as i32 - 184, 88, 88));
pub const SUBMIT: Rect = form(Rect::new(208, 364, 64, 64));

pub const RECOVER: Rect = form(Rect::new(48, crate::HEIGHT as i32 - 62, 384, 40));

/// Public geometry only. Credential tools keep their canonical coordinates and
/// are revealed inside the expanding unlock control, never in a new sheet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LockLayout {
    pub clock: Rect,
    pub clock_scale: u16,
    pub subtitle: Rect,
    pub surface: Rect,
    pub radius: i32,
    pub tool_clip: Rect,
    pub tool_offset_y: i32,
    pub tool_offset_x: i32,
    pub back: Rect,
    pub submit: Rect,
    pub caption: Rect,
    pub recover: Rect,
    pub progress: i32,
}
impl LockLayout {
    pub fn new(method: Method, progress: i32, keyboard: i32) -> Self {
        let p = progress.clamp(0, 1024);
        let offset = if method == Method::Passphrase {
            0
        } else {
            super::setup::body_offset(keyboard)
        };
        let target = match method {
            Method::Passphrase => super::UNLOCK_INPUT,
            Method::Pin => Rect::new(96, 236, 288, 48),
            Method::Pattern => super::setup::PATTERN,
        };
        let radius = match method {
            Method::Passphrase => 30,
            Method::Pin => 24,
            Method::Pattern => 32,
        };
        let origin_y = OPEN.y + OPEN.h / 2 - target.y - target.h / 2;
        let destination = form(Rect::new(target.x, target.y + offset, target.w, target.h));
        let recover =
            if super::desktop::ENABLED && crate::HEIGHT < 720 && method != Method::Passphrase {
                Rect::new(32, crate::HEIGHT as i32 - 52, 416, 38)
            } else if method == Method::Passphrase {
                Rect::new(48, 448, 384, 38)
            } else {
                Rect::new(32, 646 + offset, 416, 38)
            };
        Self {
            clock: morph(
                form(Rect::new(24, 100, 432, 98)),
                form(Rect::new(96, 82, 288, 58)),
                p,
            ),
            clock_scale: (1024 - 464 * p / 1024) as u16,
            subtitle: morph(
                form(Rect::new(24, 208, 432, 30)),
                form(Rect::new(24, 152, 432, 30)),
                p,
            ),
            surface: morph(OPEN, destination, p),
            radius: 44 + (radius - 44) * p / 1024,
            tool_clip: morph(OPEN, form(Rect::new(24, 212 + offset, 432, 432)), p),
            tool_offset_y: origin_y + (offset - origin_y) * p / 1024,
            tool_offset_x: super::desktop::FORM_OFFSET_X,
            back: morph(OPEN, super::setup::BACK, p),
            submit: morph(
                OPEN,
                if method == Method::Passphrase {
                    SUBMIT
                } else {
                    form(super::setup::next_at(keyboard))
                },
                p,
            ),
            caption: morph(
                form(Rect::new(24, OPEN.y + OPEN.h + 4, 432, 28)),
                form(Rect::new(24, recover.y - 30, 432, 28)),
                p,
            ),
            recover: morph(RECOVER, form(recover), p),
            progress: p,
        }
    }
    pub fn handed(mut self, hand: gen_desktop::Handedness) -> Self {
        for rect in [&mut self.back, &mut self.submit] {
            rect.x = hand.x(rect.x, rect.w, crate::WIDTH as i32);
        }
        self
    }
    pub fn tool_point(self, x: i32, y: i32) -> Option<(i32, i32)> {
        (self.progress > 0 && self.tool_clip.contains(x, y))
            .then_some((x - self.tool_offset_x, y - self.tool_offset_y))
    }
    /// The same surface contracts into a central control; never an extra sheet.
    pub fn authentication_surface(self, collapse: i32) -> Rect {
        let center = (
            240 + self.tool_offset_x,
            super::setup::PATTERN.y + super::setup::PATTERN.h / 2 + self.tool_offset_y,
        );
        morph(
            self.surface,
            Rect::new(center.0 - 56, center.1 - 56, 112, 112),
            collapse.clamp(0, 1024),
        )
    }
}
