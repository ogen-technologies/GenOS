//! The header's identity becomes the Controls hero without a second copy.
use super::*;
use core::fmt::Write;

pub(super) fn header_at(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    backdrop: crate::Backdrop<'_>,
) {
    if ui.modal == Some(Modal::Controls) && !layout::desktop::ENABLED {
        controls_hero(c, ui, now);
        return;
    }
    if layout::desktop::ENABLED {
        super::desktop_shell::header_background(c, ui, now, backdrop);
    }
    if layout::desktop::ENABLED
        && ui.desktop_hovered(
            Action::Desktop(crate::state::desktop_shell::DesktopAction::Overview),
            ui.header_layout().logo.inset(-6),
        )
    {
        c.round_rect(ui.header_layout().logo.inset(-6), 8, INK, 18);
    }
    status(c, ui, now);
    if layout::desktop::ENABLED && ui.header_interactive() && !ui.home_search_visible() {
        super::desktop_shell::keyboard_button(c, ui, now);
    }
    if layout::desktop::ENABLED && !ui.session_covered() && !ui.home_search_visible() {
        super::search::desktop_trigger(c, ui, now, backdrop);
    }
    let opacity = c.opacity;
    if layout::desktop::ENABLED && ui.modal == Some(Modal::Controls) {
        // One identity moves from the right header into the expanded surface.
        // Paint after the fixed chrome, never a second copy at its old slot.
        super::control_center::header_favorites(c, ui, shell, now, backdrop);
        return;
    }
    if !ui.header_interactive() {
        c.opacity = (u16::from(opacity) * 90 / 255) as u8;
    }
    for (i, control) in ui.desktop.shortcuts().iter().enumerate() {
        let Some(control) = *control else { continue };
        let r = ui.header_layout().slot(i);
        let (color, on, _) = control_state(ui, shell, control);
        if on
            || ui.pressed(Action::Control(control))
            || ui.desktop_hovered(Action::Control(control), r)
        {
            c.circle(
                r.x + r.w / 2,
                r.y + r.h / 2,
                if layout::desktop::ENABLED { 16 } else { 20 },
                color,
                18,
            );
        }
        icons::draw(
            c,
            control_icon(control),
            r.x + (r.w - 20) / 2,
            r.y + (r.h - 20) / 2,
            20,
            color,
        );
        if on {
            c.circle(r.x + r.w / 2, r.y + r.h - 5, 2, color, 255);
        }
    }
    c.opacity = opacity;
}

fn controls_hero(c: &mut Canvas<'_>, ui: &UiState, now: u64) {
    let l = ui.controls_layout(now);
    let opacity = c.opacity;
    if l.logo == layout::HEADER_LOGO {
        crate::brand::header_logo(c);
    } else {
        crate::brand::logo_at(c, l.logo);
    }
    battery_shape(c, ui, l.battery);
    let date = ui.header_date_progress(now)
        * (1024 - crate::navigation::reveal(l.progress, 0, 384))
        / 1024;
    stamp(c, ui, l.clock, l.header.clock, l.clock_scale, date);
    c.opacity = (u16::from(opacity) * u16::from(l.secondary_alpha()) / 255) as u8;
    let battery = battery_text(ui);
    if l.progress <= 256 {
        c.text(
            l.battery_value.x,
            l.battery_value.y,
            battery.as_str(),
            Font::Caption,
            battery_color(ui),
        );
    } else {
        if battery.as_str() != "–" {
            c.centered(l.battery_value, battery.as_str(), Font::Small, INK);
        }
        date_at(c, ui, l.date);
    }
    c.opacity = opacity;
}

/// One horizontal time string for header and Controls. Only clock glyphs
/// use bounded uniform atlas scaling; the other labels retain their font size.
pub(super) fn clock_at(c: &mut Canvas<'_>, ui: &UiState, bounds: Rect, scale: u16) {
    clock_aligned(c, ui, bounds, scale, 0);
}

/// Q10 alignment blends with the existing gesture: +1024 left, -1024 right.
/// The same clock text/12-hour suffix is retained throughout the transition.
pub(super) fn clock_aligned(
    c: &mut Canvas<'_>,
    ui: &UiState,
    bounds: Rect,
    scale: u16,
    alignment: i32,
) {
    let (clock, period) = clock_text(ui);
    crate::components::clock::Face::new(clock.as_str(), period)
        .horizontal(c, bounds, scale, alignment);
}

pub(super) fn launcher_clock(
    c: &mut Canvas<'_>,
    ui: &UiState,
    l: crate::launcher_space::LauncherLayout,
) {
    let (clock, period) = clock_text(ui);
    crate::components::clock::Face::new(clock.as_str(), period).launcher(c, l);
}

fn clock_text(ui: &UiState) -> (Text, Option<&'static str>) {
    let mut clock = Text::default();
    let date = ui.local_date();
    if let Some(date) = date {
        let hour = if ui.system_settings().hour_24 {
            date.hour
        } else {
            match date.hour % 12 {
                0 => 12,
                n => n,
            }
        };
        let _ = write!(clock, "{hour:02}:{:02}", date.minute);
    } else {
        let _ = clock.write_str("--:--");
    }
    let period = (!ui.system_settings().hour_24)
        .then_some(date)
        .flatten()
        .map(|date| if date.hour < 12 { "AM" } else { "PM" });
    (clock, period)
}

pub(super) fn date_at(c: &mut Canvas<'_>, ui: &UiState, bounds: Rect) {
    c.centered(bounds, date_text(ui).as_str(), Font::Small, SECONDARY);
}

pub(super) fn status(c: &mut Canvas<'_>, ui: &UiState, now: u64) {
    let header = ui.header_layout_at(now);
    status_at(c, ui, header);
    if !ui.session_covered() {
        stamp(
            c,
            ui,
            header.clock,
            header.clock,
            crate::controls_layout::HEADER_CLOCK_SCALE,
            ui.header_date_progress(now),
        );
    }
}

fn stamp(
    c: &mut Canvas<'_>,
    ui: &UiState,
    mut time_bounds: Rect,
    mut date_bounds: Rect,
    scale: u16,
    date: i32,
) {
    let (clip, opacity) = (c.clip(), c.opacity);
    let date = date.clamp(0, 1024);
    let alpha = (date * 255 / 1024) as u8;
    let slot_time = time_bounds;
    let slot_date = date_bounds;
    time_bounds.y -= 8 * date / 1024;
    date_bounds.y += 8 * (1024 - date) / 1024;
    c.opacity = (u16::from(opacity) * u16::from(255 - alpha) / 255) as u8;
    if c.opacity > 0 {
        c.clip_content(slot_time);
        clock_at(c, ui, time_bounds, scale);
        c.set_clip(clip);
    }
    c.opacity = (u16::from(opacity) * u16::from(alpha) / 255) as u8;
    if c.opacity > 0 {
        c.clip_content(slot_date);
        c.centered(date_bounds, date_text(ui).as_str(), Font::Small, INK);
        c.set_clip(clip);
    }
    c.opacity = opacity;
}

/// Lock and authentication handoff own their separate large clock.
pub(super) fn status_locked(c: &mut Canvas<'_>, ui: &UiState) {
    status_at(c, ui, ui.header_layout().without_clock());
}
fn status_at(c: &mut Canvas<'_>, ui: &UiState, l: crate::controls_layout::HeaderLayout) {
    crate::brand::logo_at(c, l.logo);
    battery_shape(c, ui, l.battery);
    c.text(
        l.battery_value.x,
        l.battery_value.y,
        battery_text(ui).as_str(),
        Font::Caption,
        battery_color(ui),
    );
}

fn battery_color(ui: &UiState) -> u32 {
    if ui.status.battery_percent.is_some_and(|p| p <= 15) {
        AMBER
    } else if ui.status.external_power == Some(true) {
        MINT
    } else {
        SECONDARY
    }
}

fn battery_shape(c: &mut Canvas<'_>, ui: &UiState, r: Rect) {
    let color = battery_color(ui);
    let radius = (r.h / 4).max(3);
    c.round_rect(r, radius, color, 235);
    c.round_rect(r.inset(1), radius - 1, DEEP, 255);
    c.round_rect(
        Rect::new(r.x + r.w + 1, r.y + (r.h - 6) / 2, 2, 6),
        1,
        color,
        190,
    );
    if let Some(percent) = ui.status.battery_percent.map(|p| p.min(100)) {
        let fill = (r.w - 6) * i32::from(percent) / 100;
        if fill > 0 {
            c.round_rect(
                Rect::new(r.x + 3, r.y + 3, fill, r.h - 6),
                radius - 2,
                color,
                if r.w >= 96 { 64 } else { 230 },
            );
        }
    }
    if ui.status.external_power == Some(true) {
        let (x, y) = (
            if r.w >= 96 { r.x + 12 } else { r.x + r.w / 2 },
            r.y + (r.h - 10) / 2,
        );
        c.line(x + 2, y, x - 2, y + 5, MINT, 255);
        c.line(x - 2, y + 5, x + 2, y + 5, MINT, 255);
        c.line(x + 2, y + 5, x - 2, y + 10, MINT, 255);
    }
}

fn battery_text(ui: &UiState) -> Text {
    let mut value = Text::default();
    if let Some(percent) = ui.status.battery_percent.map(|p| p.min(100)) {
        let _ = write!(
            value,
            "{}{percent}%",
            if ui.status.battery_estimated { "~" } else { "" }
        );
    } else if let Some(mv) = ui
        .status
        .battery_millivolts
        .filter(|mv| (1000..=20000).contains(mv))
    {
        let centivolts = (u32::from(mv) + 5) / 10;
        let _ = write!(value, "{}.{:02}V", centivolts / 100, centivolts % 100);
    } else {
        let _ = value.write_str("–");
    }
    value
}

fn date_text(ui: &UiState) -> Text {
    let mut value = Text::default();
    if let Some(date) = ui.local_date() {
        let months_fr = [
            "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.",
            "nov.", "déc.",
        ];
        let months_en = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        if ui.language() == gen_system::locale::Language::English {
            let _ = write!(
                value,
                "{} {:02}",
                months_en[usize::from(date.month - 1)],
                date.day
            );
        } else {
            let _ = write!(
                value,
                "{:02} {}",
                date.day,
                months_fr[usize::from(date.month - 1)]
            );
        }
    } else {
        let _ = value.write_str(ui.tr("Date –"));
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use gen_desktop::Handedness;
    use gen_graphics::{Command, Primitive, SceneFrame};

    #[test]
    fn short_dates_and_their_transition_stay_in_the_reserved_header_slot() {
        use gen_system::locale::Language;
        for hand in Handedness::ALL {
            for language in [Language::French, Language::English] {
                let mut ui = UiState::new();
                ui.desktop.set_handedness(hand);
                ui.system.settings.language = language;
                ui.system.settings.timezone = gen_system::time::TimeZone::UTC;
                let mut days = 0;
                for month_days in [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31, 0] {
                    ui.status.utc_seconds =
                        (month_days != 0).then_some((days + month_days - 1) * 86_400 + 86_340);
                    days += month_days;
                    let bounds = ui.header_layout().clock;
                    assert!(
                        crate::typography::width(date_text(&ui).as_str(), Font::Small) <= bounds.w
                    );
                    for progress in (0..=1024).step_by(64) {
                        let mut commands = [Command::EMPTY; 32];
                        let mut frame = SceneFrame::new(&mut commands, 1);
                        let mut canvas = Canvas::recording(&mut frame, 480, 800).unwrap();
                        canvas.opacity = 201;
                        let clip = canvas.clip();
                        stamp(
                            &mut canvas,
                            &ui,
                            bounds,
                            bounds,
                            crate::controls_layout::HEADER_CLOCK_SCALE,
                            progress,
                        );
                        assert_eq!((canvas.clip(), canvas.opacity), (clip, 201));
                        for command in frame.commands().unwrap() {
                            let Command::Draw(draw) = command else {
                                continue;
                            };
                            let visible = draw.bounds.intersection(draw.clip);
                            if visible.w > 0 && visible.h > 0 {
                                assert_eq!(visible.intersection(bounds), visible);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn compact_time_keeps_12_and_24_hour_glyphs_inside_the_reserved_slot() {
        for hand in Handedness::ALL {
            for (seconds, hour24, expected) in [
                (Some(0), true, "00:00"),
                (Some(0), false, "12:00AM"),
                (Some(43_200), false, "12:00PM"),
                (Some(86_340), true, "23:59"),
                (Some(86_340), false, "11:59PM"),
                (None, true, "--:--"),
                (None, false, "--:--"),
            ] {
                let mut ui = UiState::new();
                ui.desktop.set_handedness(hand);
                ui.system.settings.hour_24 = hour24;
                ui.system.settings.timezone = gen_system::time::TimeZone::UTC;
                ui.status.utc_seconds = seconds;
                let bounds = ui.header_layout().clock;
                let mut commands = [Command::EMPTY; 8];
                let mut frame = SceneFrame::new(&mut commands, 1);
                clock_at(
                    &mut Canvas::recording(&mut frame, 480, 800).unwrap(),
                    &ui,
                    bounds,
                    crate::controls_layout::HEADER_CLOCK_SCALE,
                );
                let commands = frame.commands().unwrap();
                assert_eq!(commands.len(), expected.len());
                for (index, (command, ch)) in commands.iter().zip(expected.chars()).enumerate() {
                    let Command::Draw(draw) = command else {
                        panic!("clock glyph")
                    };
                    assert_eq!(draw.primitive, Primitive::Glyph);
                    let font = if index < 5 { Font::Clock } else { Font::Small };
                    assert_eq!(
                        draw.parameters[0] as usize,
                        crate::typography::glyph_index(font, ch)
                    );
                    assert_eq!(
                        draw.bounds.intersection(bounds),
                        draw.bounds,
                        "{expected}: {:?}",
                        draw.bounds
                    );
                }
            }
        }
    }

    #[test]
    fn observed_battery_values_fit_the_header_without_moving_shortcuts() {
        for (percent, estimated, voltage, text) in [
            (Some(0), false, None, "0%"),
            (Some(15), false, None, "15%"),
            (Some(100), false, None, "100%"),
            (Some(255), true, None, "~100%"),
            (None, false, Some(4_100), "4.10V"),
            (None, false, Some(20_000), "20.00V"),
            (None, false, Some(999), "–"),
            (None, false, None, "–"),
        ] {
            let mut ui = UiState::new();
            ui.status.battery_percent = percent;
            ui.status.battery_estimated = estimated;
            ui.status.battery_millivolts = voltage;
            assert_eq!(battery_text(&ui).as_str(), text);
            assert!(
                crate::typography::width(text, Font::Caption) <= ui.header_layout().battery_value.w,
                "{text}"
            );
            for hand in Handedness::ALL {
                ui.desktop.set_handedness(hand);
                let l = ui.header_layout();
                for index in 0..5 {
                    assert_eq!(l.slot(index).intersection(l.battery_value).w, 0);
                    assert_eq!(l.slot(index).intersection(l.clock).w, 0);
                }
            }
        }
    }

    #[test]
    fn locked_header_omits_small_time_and_home_header_has_no_date() {
        let mut ui = UiState::new();
        ui.status.battery_percent = Some(80);
        ui.status.utc_seconds = Some(0);
        for locked in [false, true] {
            let mut commands = [Command::EMPTY; 64];
            let mut frame = SceneFrame::new(&mut commands, 1);
            let mut canvas = Canvas::recording(&mut frame, 480, 800).unwrap();
            if locked {
                status_locked(&mut canvas, &ui);
            } else {
                status(&mut canvas, &ui, 0);
            }
            let glyphs = frame.commands().unwrap().iter().filter(|command| matches!(command, Command::Draw(draw) if draw.primitive == Primitive::Glyph)).count();
            assert_eq!(glyphs, if locked { 3 } else { 8 });
        }
    }
}
