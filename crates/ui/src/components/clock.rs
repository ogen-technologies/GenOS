//! One clock face: its upright groups fold into a rail using gesture progress.
//! Atlas glyphs stay shared by CPU/GPU; no captured text surface or extra clock.
use crate::{
    Canvas, Font, Rect,
    launcher_space::{LauncherLayout, mix, morph, reveal},
    theme::{INK, SECONDARY},
    typography,
};

pub(crate) struct Face<'a> {
    text: &'a str,
    period: Option<&'a str>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use gen_desktop::Handedness;
    use gen_graphics::{Command, SceneFrame};

    fn disjoint(a: Rect, b: Rect) -> bool {
        let overlap = a.intersection(b);
        overlap.w == 0 || overlap.h == 0
    }
    #[test]
    fn rail_clock_stacks_upright_and_keeps_the_period_in_its_slot() {
        for hand in Handedness::ALL {
            for position in [0, 2048] {
                let l = LauncherLayout::new(position, 0).with_handedness(hand);
                for (text, period) in [
                    ("00:00", None),
                    ("12:59", Some("AM")),
                    ("11:59", Some("PM")),
                    ("--:--", None),
                ] {
                    let face = Face::new(text, period);
                    let p = face.launcher_pose(l);
                    assert_eq!(p.hours.x + p.hours.w / 2, l.rail.x + l.rail.w / 2);
                    assert_eq!(p.minutes.x + p.minutes.w / 2, l.rail.x + l.rail.w / 2);
                    assert!(p.hours.y + p.hours.h < p.minutes.y);
                    assert_eq!(p.separator_alpha, 0);
                    for r in [p.hours, p.minutes] {
                        assert_eq!(r.intersection(l.clock), r);
                        assert!(disjoint(r, l.search));
                        assert!(disjoint(r, l.open_tasks_rail));
                    }
                    if period.is_some() {
                        assert!(p.minutes.y + p.minutes.h < p.period.y);
                        assert_eq!(p.period.intersection(l.clock), p.period);
                    }
                    let mut commands = [Command::EMPTY; 8];
                    let mut frame = SceneFrame::new(&mut commands, 0);
                    face.launcher(&mut Canvas::recording(&mut frame, 480, 800).unwrap(), l);
                    let expected = [&text[..2], &text[3..], period.unwrap_or("")].concat();
                    assert_eq!(frame.commands().unwrap().len(), expected.len());
                    for (index, (command, ch)) in frame
                        .commands()
                        .unwrap()
                        .iter()
                        .zip(expected.chars())
                        .enumerate()
                    {
                        let Command::Draw(draw) = command else {
                            panic!("glyph")
                        };
                        assert_eq!(
                            draw.parameters[0] as usize,
                            typography::glyph_index(
                                if index < 4 { Font::Clock } else { Font::Small },
                                ch
                            )
                        );
                        assert_eq!(draw.bounds.intersection(l.clock), draw.bounds);
                    }
                }
            }
        }
    }
    #[test]
    fn fold_has_distinct_readable_groups_at_every_step_in_either_direction() {
        for hand in Handedness::ALL {
            for direction in [-1, 1] {
                for text in ["00:00", "12:59", "11:11", "--:--"] {
                    let face = Face::new(text, Some("PM"));
                    for progress in 1..=1024 {
                        let l = LauncherLayout::new(1024 + direction * progress, 0)
                            .with_handedness(hand);
                        let p = face.launcher_pose(l);
                        assert_eq!(p, face.launcher_pose(l));
                        let mut commands = [Command::EMPTY; 8];
                        let mut frame = SceneFrame::new(&mut commands, 0);
                        face.launcher(&mut Canvas::recording(&mut frame, 480, 800).unwrap(), l);
                        let glyphs: alloc::vec::Vec<_> = frame
                            .commands()
                            .unwrap()
                            .iter()
                            .map(|command| {
                                let Command::Draw(draw) = command else {
                                    panic!("glyph")
                                };
                                draw.bounds
                            })
                            .collect();
                        for a in &glyphs[..2] {
                            for b in &glyphs[2..4] {
                                assert!(disjoint(*a, *b), "{text}, p={progress}: {a:?}, {b:?}");
                            }
                        }
                        // Search may briefly overlap during transit. Its path
                        // must not displace the clock; adaptive_search pins
                        // the original clock morph for every gesture step.
                    }
                }
            }
        }
    }
    #[test]
    fn unknown_or_invalid_text_falls_back_without_panicking() {
        for text in ["", "午前", "12-34", "123456", "hh:mm"] {
            let face = Face::new(text, Some("invalide"));
            assert_eq!(face.text, "--:--");
            assert_eq!(face.period, None);
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pose {
    hours: Rect,
    separator: Rect,
    minutes: Rect,
    period: Rect,
    scale: u16,
    separator_alpha: u8,
}
impl<'a> Face<'a> {
    pub fn new(text: &'a str, period: Option<&'a str>) -> Self {
        let valid = text.len() == 5
            && text.bytes().enumerate().all(|(i, ch)| {
                if i == 2 {
                    ch == b':'
                } else {
                    ch.is_ascii_digit() || ch == b'-'
                }
            });
        Self {
            text: if valid { text } else { "--:--" },
            period: period.filter(|s| matches!(*s, "AM" | "PM")),
        }
    }
    fn horizontal_pose(&self, bounds: Rect, scale: u16, alignment: i32) -> Pose {
        let scale = scale.clamp(128, 1024);
        let width = |s| typography::width(s, Font::Clock) * i32::from(scale) / 1024;
        let suffix = self
            .period
            .map_or(0, |s| typography::width(s, Font::Small) + 4);
        let digits = width(self.text);
        let spare = (bounds.w - digits - suffix).max(0);
        let x = bounds.x + spare * (1024 - alignment.clamp(-1024, 1024)) / 2048;
        Pose {
            hours: Rect::new(x, bounds.y, width(&self.text[..2]), bounds.h),
            separator: Rect::new(x + width(&self.text[..2]), bounds.y, width(":"), bounds.h),
            minutes: Rect::new(
                x + width(&self.text[..3]),
                bounds.y,
                width(&self.text[3..]),
                bounds.h,
            ),
            period: Rect::new(x + digits + 4, bounds.y, (suffix - 4).max(0), bounds.h),
            scale,
            separator_alpha: 255,
        }
    }
    fn launcher_pose(&self, l: LauncherLayout) -> Pose {
        let v = l.communication_progress;
        if crate::layout::desktop::ENABLED {
            // A landscape rail has room for one time string. Preserve the
            // same face and gesture clock instead of stacking phone digits.
            let suffix = self
                .period
                .map_or(0, |s| typography::width(s, Font::Small) + 4);
            let fitting = (l.clock.w - suffix).max(1) * 1024
                / typography::width(self.text, Font::Clock).max(1);
            let scale = mix(mix(1024, 180, l.progress), 420, v).min(fitting).max(1);
            let height = Font::Clock.height() * scale / 1024;
            return self.horizontal_pose(
                Rect::new(
                    l.clock.x,
                    l.clock.y + (l.clock.h - height) / 2,
                    l.clock.w,
                    height,
                ),
                scale as u16,
                l.handedness.direction(v),
            );
        }
        let vertical = reveal(l.progress, 0, 650) * (1024 - v) / 1024;
        let horizontal = reveal(l.progress, 360, 1024) * (1024 - v) / 1024;
        let period_height = self.period.map_or(0, |_| Font::Small.height() + 3);
        let row_height = ((l.clock.h - period_height - 4) / 2).max(1);
        let widest = typography::width(&self.text[..2], Font::Clock)
            .max(typography::width(&self.text[3..], Font::Clock))
            .max(1);
        let rail_scale = (row_height * 1024 / Font::Clock.height())
            .min((48 - 4) * 1024 / widest)
            .clamp(128, 352);
        let base_scale = mix(mix(1024, 210, l.progress), 420, v);
        let scale = mix(base_scale, rail_scale, vertical) as u16;
        let mut p = self.horizontal_pose(l.clock, scale, l.handedness.direction(v));
        let height = Font::Clock.height() * i32::from(scale) / 1024;
        let total = height * 2 + 4 + period_height;
        let top = l.clock.y + (l.clock.h - total) / 2;
        let hours = Rect::new(l.clock.x, top, l.clock.w, height);
        let minutes = Rect::new(l.clock.x, top + height + 4, l.clock.w, height);
        // Open a vertical lane before bringing both groups onto the same x.
        // This keeps the digits distinct throughout the fold and its reversal.
        for (from, to) in [(&mut p.hours, hours), (&mut p.minutes, minutes)] {
            let old_y = from.y;
            let old_h = from.h;
            *from = morph(*from, to, horizontal);
            from.y = mix(old_y, to.y, vertical);
            from.h = mix(old_h, to.h, vertical);
        }
        p.separator = morph(
            p.separator,
            Rect::new(l.clock.x, top + height, l.clock.w, 4),
            vertical,
        );
        p.separator_alpha = (255 * (1024 - vertical) / 1024) as u8;
        let suffix = Rect::new(
            l.clock.x,
            top + height * 2 + 7,
            l.clock.w,
            Font::Small.height(),
        );
        p.period = morph(p.period, suffix, horizontal);
        p
    }
    pub fn horizontal(&self, c: &mut Canvas<'_>, bounds: Rect, scale: u16, alignment: i32) {
        let p = self.horizontal_pose(bounds, scale, alignment);
        let digits = typography::width(self.text, Font::Clock) * i32::from(p.scale) / 1024;
        // Preserve the original single-run atlas rounding at horizontal endpoints.
        c.text_scaled(
            Rect::new(p.hours.x, bounds.y, digits, bounds.h),
            self.text,
            Font::Clock,
            INK,
            p.scale,
        );
        self.draw_period(c, p.period);
    }
    fn draw_period(&self, c: &mut Canvas<'_>, bounds: Rect) {
        if let Some(period) = self.period {
            c.centered(bounds, period, Font::Small, SECONDARY);
        }
    }
    pub fn launcher(&self, c: &mut Canvas<'_>, l: LauncherLayout) {
        if l.progress == 0 || l.communication_progress == 1024 {
            self.horizontal(
                c,
                l.clock,
                mix(mix(1024, 210, l.progress), 420, l.communication_progress) as u16,
                l.handedness.direction(l.communication_progress),
            );
            return;
        }
        let p = self.launcher_pose(l);
        c.text_scaled(p.hours, &self.text[..2], Font::Clock, INK, p.scale);
        c.text_scaled(p.minutes, &self.text[3..], Font::Clock, INK, p.scale);
        self.draw_period(c, p.period);
        let opacity = c.opacity;
        c.opacity = (u16::from(opacity) * u16::from(p.separator_alpha) / 255) as u8;
        c.text_scaled(p.separator, ":", Font::Clock, INK, p.scale);
        c.opacity = opacity;
    }
}
