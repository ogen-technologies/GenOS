//! Native route transitions: bounded timing and geometry shared by CPU and GPU.
//! Only route identities and scroll offsets are retained, never private payloads.
use crate::{PrivacyPage, Rect, Screen, layout};
pub use gen_desktop::appearance::NavigationAnimation as Animation;
mod content;
pub(crate) use content::ContentMotion;

/// Reversible smooth reveal over a bounded interval; returns normalized Q10.
/// The caller owns progression, so gestures and their continuations share the
/// same curve without starting another animation clock.
pub fn reveal(progress: i32, start: i32, end: i32) -> i32 {
    let p = (progress - start).clamp(0, end - start) * 1024 / (end - start);
    (i64::from(p) * i64::from(p) * i64::from(3072 - 2 * p) / (1024 * 1024)) as i32
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Forward,
    Back,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Spec {
    pub animation: Animation,
    duration_ms: u16,
}
impl Spec {
    pub fn new(animation: Animation, duration_ms: u16) -> Self {
        Self {
            animation,
            duration_ms: duration_ms.clamp(120, 600),
        }
    }
    pub const fn duration_ms(self) -> u16 {
        self.duration_ms
    }
}
impl Default for Spec {
    fn default() -> Self {
        Self {
            animation: Animation::Slide,
            duration_ms: 280,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Route {
    pub screen: Screen,
    pub privacy: PrivacyPage,
    pub scroll: i32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layer {
    pub x: i32,
    pub clip: Rect,
    pub alpha: u8,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Style {
    pub from: Layer,
    pub to: Layer,
    pub edge: Option<i32>,
}
impl Style {
    /// Project translation and clipping, while scene coordinates and glyphs
    /// retain their canonical orientation. Apply once at the presentation edge.
    pub fn with_handedness(mut self, handedness: gen_desktop::Handedness) -> Self {
        for layer in [&mut self.from, &mut self.to] {
            layer.x = handedness.direction(layer.x);
            layer.clip.x = handedness.x(layer.clip.x, layer.clip.w, crate::WIDTH as i32);
        }
        self.edge = self
            .edge
            .map(|edge| handedness.x(edge, 0, crate::WIDTH as i32));
        self
    }
    pub fn new(animation: Animation, direction: Direction, progress: i32) -> Self {
        let p = progress.clamp(0, 1024);
        let w = crate::WIDTH as i32;
        let area = Rect::new(
            0,
            layout::HEADER_HEIGHT,
            w,
            crate::HEIGHT as i32 - layout::HEADER_HEIGHT,
        );
        let mut from = Layer {
            x: 0,
            clip: area,
            alpha: 255,
        };
        let mut to = from;
        let edge = if animation == Animation::Slide {
            let edge = match direction {
                Direction::Forward => {
                    from.x = -w * p / 4096;
                    to.x = w * (1024 - p) / 1024;
                    from.clip.w = to.x;
                    to.clip.x = to.x;
                    to.clip.w = w - to.x;
                    to.x
                }
                Direction::Back => {
                    from.x = w * p / 1024;
                    to.x = -w * (1024 - p) / 4096;
                    to.clip.w = from.x;
                    from.clip.x = from.x;
                    from.clip.w = w - from.x;
                    from.x
                }
            };
            (edge > 0 && edge < w).then_some(edge)
        } else {
            let p = if animation == Animation::None {
                1024
            } else {
                p
            };
            from.alpha = ((1024 - p) * 255 / 1024) as u8;
            to.alpha = (p * 255 / 1024) as u8;
            None
        };
        Self { from, to, edge }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Motion<R = Route> {
    pub from: R,
    pub to: R,
    pub direction: Direction,
    pub spec: Spec,
    start: u64,
    duration: u64,
    origin: i32,
    target: i32,
    tracking: bool,
}
impl<R: Copy> Motion<R> {
    pub fn new(from: R, to: R, direction: Direction, spec: Spec, now: u64) -> Self {
        Self {
            from,
            to,
            direction,
            spec,
            start: now,
            duration: u64::from(spec.duration_ms),
            origin: 0,
            target: 1024,
            tracking: false,
        }
    }
    pub(crate) fn started_at(self, instant: u64) -> bool {
        self.start == instant
    }
    pub fn progress(self, now: u64) -> i32 {
        if self.tracking {
            return self.origin;
        }
        let t = (now.saturating_sub(self.start).min(self.duration) * 1024 / self.duration.max(1))
            as i64;
        let p = 1024 - (1024 - t).pow(3) / (1024 * 1024);
        self.origin + ((i64::from(self.target - self.origin) * p) / 1024) as i32
    }
    pub fn reverse(&mut self, now: u64) {
        self.origin = self.progress(now);
        self.target = 1024 - self.target;
        self.start = now;
        self.duration =
            (u64::from(self.spec.duration_ms) * self.origin.abs_diff(self.target) as u64 / 1024)
                .max(1);
    }
    pub fn tracking(self) -> bool {
        self.tracking
    }
    pub fn track(&mut self, progress: i32) {
        self.origin = progress.clamp(0, 1024);
        self.tracking = true;
    }
    pub fn settle(&mut self, progress: i32, commit: bool, now: u64) {
        self.origin = progress.clamp(0, 1024);
        self.target = if commit { 1024 } else { 0 };
        self.tracking = false;
        self.start = now;
        self.duration =
            (u64::from(self.spec.duration_ms) * self.origin.abs_diff(self.target) as u64 / 1024)
                .max(1);
    }
    pub fn destination(self) -> R {
        if self.target == 1024 {
            self.to
        } else {
            self.from
        }
    }
    pub fn source(self) -> R {
        if self.target == 1024 {
            self.from
        } else {
            self.to
        }
    }
    pub fn active(self, now: u64) -> bool {
        self.tracking || now < self.start.saturating_add(self.duration)
    }
    pub fn style(self, now: u64) -> Style {
        Style::new(self.spec.animation, self.direction, self.progress(now))
    }
}
