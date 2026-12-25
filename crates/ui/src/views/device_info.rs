//! Read-only hardware observations and CPU pipeline timings. Missing readings
//! stay unknown; elapsed rendering time is never presented as measured vsync.
use super::*;
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState) {
    let tr = |fr, en| ui.language().choose(fr, en);
    title(c, ui, tr("Appareil", "Device"));
    for r in [
        Rect::new(24, 164, 432, 128),
        Rect::new(24, 310, 432, 128),
        Rect::new(24, 456, 432, 188),
    ] {
        Material::Card.paint(c, r, 24, None, ui.high_contrast);
    }
    c.text(44, 182, tr("Batterie", "Battery"), Font::Label, INK);
    match (ui.status.battery_percent, ui.status.battery_millivolts) {
        (Some(percent), mv) => {
            label(
                c,
                44,
                218,
                format_args!(
                    "{}{percent}%",
                    if ui.status.battery_estimated { "~" } else { "" }
                ),
                Font::Title,
                MINT,
            );
            if let Some(mv) = mv {
                label(
                    c,
                    186,
                    224,
                    format_args!("{mv} mV"),
                    Font::Caption,
                    SECONDARY,
                );
            }
            if ui.status.battery_estimated {
                c.text(
                    44,
                    278,
                    tr("Niveau estimé par tension", "Voltage-based estimate"),
                    Font::Small,
                    SECONDARY,
                );
            }
        }
        (_, Some(mv)) => label(c, 44, 218, format_args!("{mv} mV"), Font::Title, MINT),
        _ => c.text(
            44,
            218,
            tr("Indisponible", "Unavailable"),
            Font::Body,
            SECONDARY,
        ),
    }
    c.text(
        44,
        258,
        match ui.status.external_power {
            Some(true) => tr("Alimentation externe connectée", "External power connected"),
            Some(false) => tr("Sur batterie", "On battery"),
            None => tr("État d’alimentation inconnu", "Power state unknown"),
        },
        Font::Small,
        SECONDARY,
    );
    c.text(44, 328, tr("Heure locale", "Local time"), Font::Label, INK);
    if let Some(date) = ui.local_date() {
        label(
            c,
            44,
            364,
            format_args!("{:02}:{:02}", date.hour, date.minute),
            Font::Title,
            MINT,
        );
    } else {
        c.text(44, 364, "–", Font::Title, SECONDARY);
        use gen_hal::status::ClockProblem;
        c.text(
            110,
            372,
            match ui.status.clock_problem {
                Some(ClockProblem::Timeout) => tr("Horloge : délai dépassé", "Clock: timed out"),
                Some(ClockProblem::InvalidCalendar) => {
                    tr("Calendrier à régler", "Calendar needs setting")
                }
                Some(ClockProblem::Transport) => tr("Horloge inaccessible", "Clock inaccessible"),
                Some(ClockProblem::Unsupported) => tr("Horloge non reconnue", "Clock unsupported"),
                None => tr("Horloge indisponible", "Clock unavailable"),
            },
            Font::Small,
            SECONDARY,
        );
    }
    c.text(
        44,
        404,
        ui.system_settings().timezone.name(),
        Font::Small,
        SECONDARY,
    );
    if let Some(code) = ui.status.clock_diagnostic {
        label(
            c,
            300,
            404,
            format_args!("Diag {code:06X}"),
            Font::Small,
            SECONDARY,
        );
    }
    c.text(
        44,
        474,
        tr("Temps CPU par image", "CPU time per frame"),
        Font::Label,
        INK,
    );
    c.text(
        44,
        626,
        match ui.graphics_mode() {
            gen_system::graphics::Mode::Maximum => tr("Profil : Maximum", "Profile: Maximum"),
            gen_system::graphics::Mode::Balanced => tr("Profil : Équilibré", "Profile: Balanced"),
            gen_system::graphics::Mode::Low => tr("Profil : Économe", "Profile: Low"),
        },
        Font::Small,
        SECONDARY,
    );
    if let Some(stats) = ui.status.cpu_frame {
        let p = stats.timing;
        for (i, (name, value)) in [
            (tr("Rendu", "Render"), p.render_us),
            (tr("Échelle", "Scale"), p.scale_us),
            (tr("Transfert", "Transfer"), p.present_us),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 44 + i as i32 * 136;
            c.text(x, 520, name, Font::Small, SECONDARY);
            label(
                c,
                x,
                550,
                format_args!("{}.{:01} ms", value / 1000, value % 1000 / 100),
                Font::Label,
                MINT,
            );
        }
        label(
            c,
            44,
            604,
            format_args!(
                "{} {}",
                stats.samples,
                tr("images mesurées", "measured frames")
            ),
            Font::Small,
            SECONDARY,
        );
    } else {
        c.text(
            44,
            534,
            tr("Mesures en attente", "Waiting for measurements"),
            Font::Caption,
            SECONDARY,
        );
    }
}
