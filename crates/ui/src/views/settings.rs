//! Native, grouped settings. Catalogue geometry is also the touch geometry;
//! values are read-only projections and mutations remain typed host effects.
use super::*;
use crate::{
    layout::settings as g,
    settings::{
        ENTRIES, Entry, Kind, SettingsPage as P, Slider, SystemPreference as Preference, Toggle,
        Value as SettingValue,
    },
};
use core::fmt::Write;

pub(super) fn settings(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    screen: Screen,
    offset: i32,
) {
    let tr = |fr, en| ui.language().choose(fr, en);
    let color_title = ui.appearance_color_target().title();
    let heading = if layout::desktop::ENABLED {
        g::desktop(ui).heading
    } else {
        layout::navigation::title(layout::navigation::page_row(screen), ui.handedness())
    };
    fitted(
        c,
        heading.x,
        heading.y + 10,
        heading.w,
        if screen.settings_page() == Some(P::Color) {
            tr(color_title.0, color_title.1)
        } else {
            screen
                .settings_page()
                .map_or(tr("Paramètres", "Settings"), |p| p.title(ui.language()))
        },
        Font::Heading,
        INK,
    );
    let status = if screen.settings_page() == Some(P::Assistant) && ui.assistant_pending() {
        tr("Enregistrement…", "Saving…")
    } else if screen.settings_page() == Some(P::Assistant)
        && ui.assistant_snapshot().error.is_some()
    {
        tr(
            "Modification non appliquée. Réessayez.",
            "Change not applied. Try again.",
        )
    } else if screen.settings_page() == Some(P::KeyPortfolio)
        && ui.key_portfolio_pending().is_some()
    {
        tr("Demande en cours…", "Request pending…")
    } else if screen.settings_page() == Some(P::KeyPortfolio)
        && ui.key_portfolio.projection.error.is_some()
    {
        tr(
            "Le portefeuille est indisponible. Actualisez avant de réessayer.",
            "Portfolio unavailable. Refresh before retrying.",
        )
    } else if let Some(error) = ui
        .connectivity_failure()
        .filter(|_| UiState::connectivity_page(screen))
    {
        crate::connectivity::failure_label(error, ui.language())
    } else if ui.connectivity_pending().is_some() && UiState::connectivity_page(screen) {
        tr("Demande en cours…", "Request pending…")
    } else if ui.settings_ui.pending.is_some() {
        tr("Enregistrement…", "Saving…")
    } else if ui.settings_ui.failed {
        tr(
            "Échec de l’enregistrement. Réessayez.",
            "Could not save. Try again.",
        )
    } else if !ui.secure_storage {
        tr("Session temporaire", "Temporary session")
    } else {
        ""
    };
    c.text(
        if layout::desktop::ENABLED {
            g::desktop(ui).status.x
        } else {
            layout::desktop::BODY_LEFT + 2
        },
        if layout::desktop::ENABLED {
            g::desktop(ui).status.y
        } else {
            132
        },
        status,
        Font::Small,
        if ui.settings_ui.failed {
            RED
        } else {
            SECONDARY
        },
    );
    if g::searchable(screen) {
        search_field(c, ui, screen, now);
    }
    let area = g::viewport(ui, screen, now);
    let clip = c.clip();
    c.clip_content(area);
    let origin = area.y - offset;
    if ui.assistant_intent_visible() {
        super::assistant_intent::draw(c, ui, area, origin, now);
    } else if screen == Screen::Settings && ui.settings_has_query() {
        search_results(c, ui, area, origin);
    } else {
        for row in g::rows_for(ui, screen, origin) {
            let e = &ENTRIES[row.index];
            if row.first {
                if !e.group.0.is_empty() {
                    c.text(
                        row.rect.x + 4,
                        row.heading_y + 5,
                        tr(e.group.0, e.group.1),
                        Font::Small,
                        SECONDARY,
                    );
                }
                if row.group.intersection(area).h > 0 {
                    Material::Card.paint(c, row.group, 22, None, ui.high_contrast);
                }
            }
            if row.rect.intersection(area).h <= 0 {
                continue;
            }
            entry(c, ui, shell, e, row.rect, row.index, screen);
            if !row.last {
                separator(c, row.rect);
            }
        }
        dynamic(c, ui, shell, screen, area, origin, now);
    }
    c.set_clip(clip);
    let height = ui.settings_content_height(screen);
    if height > area.h {
        // Shared scrollbar uses a validated uniform content height. Rounding up
        // by <1 row only affects the indicator, never the exact scroll bounds.
        list_scrollbar(
            c,
            layout::ListLayout {
                viewport: area,
                row_height: g::ROW_HEIGHT,
            },
            (height as usize).div_ceil(g::ROW_HEIGHT as usize),
            offset,
        );
    }
}
fn search_field(c: &mut Canvas<'_>, ui: &UiState, screen: Screen, now: u64) {
    Material::Inset.paint(c, g::search(ui), 20, None, ui.high_contrast);
    icons::draw(
        c,
        Icon::Search,
        g::search(ui).x + 18,
        g::search(ui).y + 17,
        20,
        SECONDARY,
    );
    let text = Rect::new(
        g::search(ui).x + 54,
        g::search(ui).y + 17,
        g::search(ui).w - 114,
        Font::Body.height(),
    );
    let query = ui.settings_query_for(screen);
    if query.is_empty() && !ui.settings_searching() {
        fitted(
            c,
            text.x,
            text.y,
            text.w,
            ui.language().choose(
                if screen == Screen::Settings {
                    "Rechercher dans Paramètres"
                } else {
                    "Ville ou région"
                },
                if screen == Screen::Settings {
                    "Search Settings"
                } else {
                    "City or region"
                },
            ),
            Font::Body,
            SECONDARY,
        );
    } else {
        let before = &query[..ui.settings_query_cursor_for(screen)];
        let dx = (crate::typography::width(before, Font::Body) - text.w + 4).max(0);
        let clip = c.clip();
        c.clip_content(text);
        c.text(text.x - dx, text.y, query, Font::Body, INK);
        if ui.settings_searching() && ui.keyboard.caret_visible(now) {
            c.round_rect(
                Rect::new(
                    text.x - dx + crate::typography::width(before, Font::Body),
                    text.y,
                    2,
                    text.h,
                ),
                0,
                MINT,
                255,
            );
        }
        c.set_clip(clip);
    }
    if !query.is_empty() {
        icons::draw(
            c,
            Icon::Close,
            g::clear(ui).x + 14,
            g::clear(ui).y + 16,
            16,
            SECONDARY,
        );
    }
}
pub(super) fn separator(c: &mut Canvas<'_>, row: Rect) {
    c.round_rect(
        Rect::new(row.x + 72, row.y + row.h - 1, row.w - 92, 1),
        0,
        INK,
        12,
    );
}
pub(super) fn arrow(c: &mut Canvas<'_>, row: Rect) {
    icons::draw(
        c,
        Icon::Arrow,
        row.x + row.w - 34,
        row.y + (row.h - 16) / 2,
        16,
        MUTED,
    );
}
fn entry(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    e: &Entry,
    r: Rect,
    index: usize,
    screen: Screen,
) {
    if matches!(e.kind, Kind::Preview) {
        visual_preview(c, ui, r, screen);
        return;
    }
    if ui
        .settings_entry_action(index, shell)
        .is_some_and(|a| ui.pressed(a))
    {
        c.round_rect(r.inset(3), 18, INK, 12);
    }
    let account = matches!(e.kind, Kind::Account);
    round_button(
        c,
        Rect::new(
            r.x + 16,
            r.y + if account { 20 } else { 12 },
            if account { 56 } else { 40 },
            if account { 56 } else { 40 },
        ),
        if account && ui.desktop.account().profile() != Profile::LocalOnly {
            Icon::Cloud
        } else {
            e.icon
        },
        if matches!(e.kind, Kind::Info) {
            SECONDARY
        } else {
            MINT
        },
        false,
    );
    if let Kind::Color(target) = e.kind {
        c.round_rect(
            Rect::new(r.x + 20, r.y + 16, 32, 32),
            16,
            ui.desktop.appearance().color(target).value(),
            255,
        );
        c.stroke_circle((r.x + 36) * 256, (r.y + 32) * 256, 16 * 256, 192, INK, 80);
    }
    let x = r.x + if account { 88 } else { 72 };
    let mut value = value(ui, shell, e.value);
    if let Kind::Color(target) = e.kind {
        if target == gen_desktop::appearance::ColorTarget::Glass
            && ui.desktop.appearance().glass.tint().is_none()
        {
            let _ = value.write_str(ui.language().choose("Automatique", "Automatic"));
        } else {
            let _ = write!(
                value,
                "#{:06X}",
                ui.desktop.appearance().color(target).value()
            );
        }
    }
    if let Kind::Choice(Action::SystemPreference(Preference::Graphics(mode))) = e.kind {
        let (fr, en) = match mode {
            gen_system::graphics::Mode::Maximum => {
                ("Tous les effets du système", "All system effects")
            }
            gen_system::graphics::Mode::Balanced => (
                "Effets adaptés, animations conservées",
                "Adapted effects, animations retained",
            ),
            gen_system::graphics::Mode::Low => {
                ("Effets et animations réduits", "Reduced effects and motion")
            }
        };
        let _ = value.write_str(ui.language().choose(fr, en));
    }
    let has_detail = !value.as_str().is_empty();
    let width = r.w
        - (x - r.x)
        - match e.kind {
            Kind::Toggle(_) => 84,
            Kind::Choice(Action::AppearanceTheme(_)) => 140,
            Kind::Choice(_) => 56,
            _ => 44,
        };
    fitted(
        c,
        x,
        r.y + if account {
            22
        } else if has_detail {
            9
        } else {
            21
        },
        width,
        e.name(ui.language()),
        Font::Label,
        INK,
    );
    if has_detail {
        fitted(
            c,
            x,
            r.y + if account { 57 } else { 37 },
            width,
            value.as_str(),
            Font::Small,
            SECONDARY,
        );
    }
    match e.kind {
        Kind::Account | Kind::Link(_) | Kind::Color(_) => arrow(c, r),
        Kind::Toggle(t) => toggle(
            c,
            r.x + r.w - 72,
            r.y + 18,
            toggle_value(ui, shell, t),
            MINT,
        ),
        Kind::Choice(a) if selected(ui, a) => {
            icons::draw(c, Icon::Check, r.x + r.w - 44, r.y + 21, 22, MINT)
        }
        Kind::Slider(kind) => {
            let slider = g::slider(r, kind);
            let v = ui.settings_slider_value(kind);
            let unit = match kind {
                Slider::GlassBorder => " pt",
                Slider::Red | Slider::Green | Slider::Blue => "",
                _ => "%",
            };
            label(
                c,
                r.x + r.w - 74,
                r.y + 20,
                format_args!("{v}{unit}"),
                Font::Small,
                SECONDARY,
            );
            if kind == Slider::Concentration {
                c.text(
                    r.x + 28,
                    r.y + 44,
                    ui.language().choose("Bulle", "Bubble"),
                    Font::Small,
                    SECONDARY,
                );
                c.text(
                    r.x + r.w - 82,
                    r.y + 44,
                    ui.language().choose("Diamant", "Diamond"),
                    Font::Small,
                    SECONDARY,
                );
            }
            c.round_rect(slider.track, 2, INK, 30);
            c.round_rect(
                Rect::new(
                    slider.track.x,
                    slider.track.y,
                    slider.x(v) - slider.track.x,
                    4,
                ),
                2,
                MINT,
                210,
            );
            c.round_rect(slider.thumb(v), 12, INK, 235);
        }
        _ => {}
    }
    if let Kind::Choice(Action::AppearanceTheme(theme)) = e.kind {
        let palette = theme.apply(ui.desktop.appearance()).wallpaper;
        for (i, target) in [
            gen_desktop::appearance::ColorTarget::OrbOne,
            gen_desktop::appearance::ColorTarget::OrbTwo,
            gen_desktop::appearance::ColorTarget::OrbThree,
        ]
        .into_iter()
        .enumerate()
        {
            c.round_rect(
                Rect::new(r.x + r.w - 126 + i as i32 * 22, r.y + 24, 16, 16),
                8,
                palette.color(target).value(),
                255,
            );
        }
    }
}
fn visual_preview(c: &mut Canvas<'_>, ui: &UiState, r: Rect, screen: Screen) {
    let tile = r.inset(4);
    let Some(pair) = c.public_backdrop() else {
        return;
    };
    c.optical_glass(
        tile,
        pair.sharp,
        Rect::new(tile.x + c.offset_x, tile.y + c.offset_y, tile.w, tile.h),
        20,
        gen_graphics::glass::Glass::new(0, 0, 0),
    );
    let lens = Rect::new(r.x + 34, r.y + 30, 88, 88);
    Material::Overlay.paint(c, lens, 44, Some(pair.filtered), ui.high_contrast);
    icons::draw(c, Icon::Search, lens.x + 27, lens.y + 27, 34, INK);
    let bar = Rect::new(r.x + 150, r.y + 52, r.w - 182, 52);
    Material::Overlay.paint(c, bar, 26, Some(pair.filtered), ui.high_contrast);
    for i in 0..3 {
        icons::draw(
            c,
            [Icon::Call, Icon::People, Icon::Message][i],
            bar.x + 24 + i as i32 * 54,
            bar.y + 15,
            22,
            INK,
        );
    }
    let (fr, en) = if ui.high_contrast {
        ("Contraste renforcé", "High contrast")
    } else if !ui.graphics_mode().optics() {
        ("Optique en mode Maximum", "Optics in Maximum mode")
    } else {
        ("OGEN", "OGEN")
    };
    c.text(
        r.x + 18,
        r.y + r.h - 30,
        ui.language().choose(fr, en),
        Font::Small,
        SECONDARY,
    );
    if screen.settings_page() == Some(P::Color) {
        let mut text = Text::default();
        let _ = write!(
            text,
            "#{:06X}",
            ui.desktop
                .appearance()
                .color(ui.appearance_color_target())
                .value()
        );
        c.text(
            r.x + r.w - 104,
            r.y + r.h - 30,
            text.as_str(),
            Font::Small,
            INK,
        );
    }
}
fn toggle_value(ui: &UiState, shell: &Shell, t: Toggle) -> bool {
    match t {
        Toggle::TerminalStartup => ui.desktop().terminal_startup(),
        Toggle::Motion => ui.prefers_reduced_motion(),
        Toggle::Contrast => ui.high_contrast,
        Toggle::Clock => ui.system_settings().hour_24,
        Toggle::AssistantEnabled => ui.assistant_snapshot().preferences.enabled,
        Toggle::AssistantVoice => ui.assistant_snapshot().preferences.voice,
        Toggle::Resource(r) => !shell.policy().killed(r),
    }
}
fn selected(ui: &UiState, a: Action) -> bool {
    let s = ui.system_settings();
    match a {
        Action::SystemPreference(p) => match p {
            Preference::Language(v) => s.language == v,
            Preference::Keyboard(v) => s.keyboard == v,
            Preference::TimeZone(v) => s.timezone == v,
            Preference::Hour24(v) => s.hour_24 == v,
            Preference::ReducedMotion(v) => ui.prefers_reduced_motion() == v,
            Preference::HighContrast(v) => ui.high_contrast == v,
            Preference::AutoLock(v) => s.auto_lock == v,
            Preference::Graphics(v) => s.graphics == v,
        },
        Action::NavigationAnimation(v) => ui.desktop.navigation_animation() == v,
        Action::Handedness(v) => ui.handedness() == v,
        Action::Refraction(v) => ui.desktop.glass_refraction() == v,
        Action::AppearanceTheme(v) => v.selected(ui.desktop.appearance()),
        Action::GlassTintAutomatic => ui.desktop.appearance().glass.tint().is_none(),
        _ => false,
    }
}
fn value(ui: &UiState, shell: &Shell, v: SettingValue) -> Text {
    use SettingValue as V;
    let mut text = Text::default();
    let tr = |fr, en| ui.language().choose(fr, en);
    let s = ui.system_settings();
    let simple = match v {
        V::Theme => {
            if let Some(theme) = gen_desktop::appearance::Theme::ALL
                .into_iter()
                .find(|theme| theme.selected(ui.desktop.appearance()))
            {
                let (fr, en) = theme.title();
                tr(fr, en)
            } else {
                tr("Personnalisé", "Custom")
            }
        }
        V::None | V::Clock => "",
        V::Assistant => match ui.assistant_snapshot().projection.availability {
            gen_system::assistant::Availability::Unavailable => {
                tr("Aucun moteur admis", "No admitted engine")
            }
            gen_system::assistant::Availability::NeedsConsent => {
                tr("Consentement requis", "Consent required")
            }
            gen_system::assistant::Availability::Ready => {
                tr("Disponible à l’appui", "Ready on press")
            }
            gen_system::assistant::Availability::Busy => {
                tr("Demande en cours", "Request in progress")
            }
        },
        V::Language => match s.language {
            gen_system::locale::Language::French => "Français",
            gen_system::locale::Language::English => "English",
        },
        V::Keyboard => match s.keyboard {
            gen_system::locale::KeyboardLayout::Azerty => "AZERTY",
            gen_system::locale::KeyboardLayout::Qwerty => "QWERTY",
        },
        V::TimeZone => s.timezone.name(),
        V::Graphics => match s.graphics {
            gen_system::graphics::Mode::Maximum => "Maximum",
            gen_system::graphics::Mode::Balanced => tr("Équilibré", "Balanced"),
            gen_system::graphics::Mode::Low => tr("Économe", "Low"),
        },
        V::Animation => match ui.desktop.navigation_animation() {
            crate::navigation::Animation::Slide => tr("Glissement", "Slide"),
            crate::navigation::Animation::Fade => tr("Fondu", "Fade"),
            crate::navigation::Animation::None => tr("Aucune", "None"),
        },
        V::Hand => match ui.handedness() {
            gen_desktop::Handedness::Right => tr("Droite", "Right"),
            gen_desktop::Handedness::Left => tr("Gauche", "Left"),
        },
        V::AutoLock => s.auto_lock.label(),
        V::Credential => {
            if !ui.secure_storage {
                tr("Session temporaire", "Temporary session")
            } else {
                match ui.lock_method() {
                    gen_system::credential::Method::Pattern => tr("Schéma", "Pattern"),
                    gen_system::credential::Method::Pin => tr("Code PIN", "PIN"),
                    gen_system::credential::Method::Passphrase => {
                        tr("Phrase secrète", "Passphrase")
                    }
                }
            }
        }
        V::Storage => {
            if ui.secure_storage {
                tr("Coffre local chiffré", "Encrypted local vault")
            } else {
                tr(
                    "Session temporaire · non persistante",
                    "Temporary · not persisted",
                )
            }
        }
        V::Power => match ui.status.external_power {
            Some(true) => tr("Alimentation externe", "External power"),
            Some(false) => tr("Sur batterie", "On battery"),
            None => tr("Indisponible", "Unavailable"),
        },
        V::Transport => {
            crate::state::connectivity_rows::phase_label(ui.connectivity_status(), ui.language())
        }
        V::Account => {
            if ui.desktop.account().profile() == Profile::LocalOnly {
                tr("Profil local · sans compte", "Local profile · no account")
            } else if ui.desktop.account().connected() {
                tr("Compte G-CLOUD", "G-CLOUD account")
            } else {
                tr("G-CLOUD · non connecté", "G-CLOUD · not connected")
            }
        }
        V::Version => env!("CARGO_PKG_VERSION"),
        _ => "",
    };
    let _ = text.write_str(simple);
    match v {
        V::Refraction => {
            let _ = write!(text, "{}%", ui.desktop.glass_refraction());
        }
        V::AppCount => {
            let _ = write!(text, "{} {}", ui.app_count(), tr("applications", "apps"));
        }
        V::Fields => {
            let count = Field::ALL
                .into_iter()
                .chain(shell.declared_fields())
                .filter(|f| shell.widget_shared(*f))
                .count();
            let _ = write!(text, "{} {}", count, tr("champs partagés", "shared fields"));
        }
        V::Battery => {
            if let Some(p) = ui.status.battery_percent {
                let _ = write!(
                    text,
                    "{}{p}%",
                    if ui.status.battery_estimated { "~" } else { "" }
                );
            } else {
                let _ = text.write_str(tr("Indisponible", "Unavailable"));
            }
        }
        V::Voltage => {
            if let Some(mv) = ui.status.battery_millivolts {
                let _ = write!(text, "{mv} mV");
            } else {
                let _ = text.write_str(tr("Indisponible", "Unavailable"));
            }
        }
        V::Time => {
            if let Some(d) = ui.local_date() {
                let hour = if s.hour_24 {
                    d.hour
                } else {
                    let h = d.hour % 12;
                    if h == 0 { 12 } else { h }
                };
                let _ = write!(
                    text,
                    "{:02}:{:02}{} · {:02}/{:02}/{:04}",
                    hour,
                    d.minute,
                    if s.hour_24 {
                        ""
                    } else if d.hour < 12 {
                        " AM"
                    } else {
                        " PM"
                    },
                    d.day,
                    d.month,
                    d.year
                );
            } else {
                let _ = text.write_str(tr("Horloge indisponible", "Clock unavailable"));
            }
        }
        V::Resolution => {
            let _ = write!(text, "{} × {}", crate::WIDTH, crate::HEIGHT);
        }
        _ => {}
    }
    text
}
fn dynamic(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    screen: Screen,
    area: Rect,
    origin: i32,
    now: u64,
) {
    let Some(page) = screen.settings_page() else {
        return;
    };
    if page == P::KeyPortfolio {
        super::key_portfolio::draw(c, ui, screen, area, origin, now);
        return;
    }
    let count = ui.settings_dynamic_count(screen);
    if UiState::connectivity_page(screen) {
        super::connectivity::draw(c, ui, screen, area, origin, now);
        return;
    }
    let zone = page == P::TimeZone;
    if !matches!(page, P::Applications | P::WidgetData | P::TimeZone) {
        return;
    }
    let top = origin + g::static_height(screen);
    if !zone {
        c.text(
            g::body_for(ui, 0, 0).x + 4,
            top + 5,
            ui.language().choose(
                if page == P::Applications {
                    "Installées"
                } else {
                    "Publications autorisées"
                },
                if page == P::Applications {
                    "Installed"
                } else {
                    "Allowed publications"
                },
            ),
            Font::Small,
            SECONDARY,
        );
    }
    let list = layout::ListLayout {
        viewport: area,
        row_height: g::ROW_HEIGHT,
    };
    let start = top + if zone { 0 } else { g::GROUP_HEIGHT };
    if count > 0 {
        Material::Card.paint(
            c,
            g::body_for(ui, start, count as i32 * g::ROW_HEIGHT),
            22,
            None,
            ui.high_contrast,
        );
    }
    let visible_start = ((area.y - start).max(0) / g::ROW_HEIGHT) as usize;
    let visible_end = ((area.y + area.h - start).max(0) / list.row_height + 1) as usize;
    for i in visible_start..visible_end.min(count) {
        let r = g::body_for(ui, start + i as i32 * g::ROW_HEIGHT, g::ROW_HEIGHT);
        match page {
            P::Applications => {
                if let Some(id) = ui.installed_app(i) {
                    application_icon(
                        c,
                        ui,
                        Rect::new(40, r.y + 10, 44, 44),
                        id,
                        ui.pressed(Action::InspectApp(id)),
                        None,
                    );
                    fitted(c, 100, r.y + 10, 304, ui.app_label(id), Font::Label, INK);
                    let item = ui.catalog_item(id);
                    c.text(
                        100,
                        r.y + 38,
                        ui.language().choose(
                            if item.is_some_and(|a| a.removable) {
                                "Application installée"
                            } else {
                                "Application système"
                            },
                            if item.is_some_and(|a| a.removable) {
                                "Installed app"
                            } else {
                                "System app"
                            },
                        ),
                        Font::Small,
                        SECONDARY,
                    );
                    arrow(c, r);
                }
            }
            P::WidgetData => {
                if let Some(field) = Field::ALL.into_iter().chain(shell.declared_fields()).nth(i) {
                    round_button(
                        c,
                        Rect::new(40, r.y + 12, 40, 40),
                        field_icon(field),
                        SECONDARY,
                        false,
                    );
                    fitted(
                        c,
                        96,
                        r.y + 10,
                        274,
                        shell.field_name(field),
                        Font::Label,
                        INK,
                    );
                    fitted(
                        c,
                        96,
                        r.y + 38,
                        274,
                        shell.field_owner_name(field),
                        Font::Small,
                        SECONDARY,
                    );
                    toggle(c, 384, r.y + 18, shell.widget_shared(field), MINT);
                }
            }
            P::TimeZone => {
                if let Some(z) = ui.system.zones.get(i) {
                    fitted(c, 44, r.y + 22, 344, z.name(), Font::Body, INK);
                    if ui.system_settings().timezone == z {
                        icons::draw(c, Icon::Check, 412, r.y + 22, 20, MINT);
                    }
                }
            }
            _ => {}
        }
        if i + 1 < count {
            separator(c, r);
        }
    }
    if count == 0 {
        c.centered(
            Rect::new(40, start + 36, 400, 32),
            ui.language().choose("Aucun résultat", "No results"),
            Font::Body,
            SECONDARY,
        );
    }
}

fn search_results(c: &mut Canvas<'_>, ui: &UiState, area: Rect, origin: i32) {
    let count = ui.settings_result_count();
    if count == 0 {
        c.centered(
            Rect::new(40, area.y + 48, 400, 32),
            ui.language().choose("Aucun résultat", "No results"),
            Font::Body,
            SECONDARY,
        );
        return;
    }
    Material::Card.paint(
        c,
        g::body_for(ui, origin, count as i32 * g::ROW_HEIGHT),
        22,
        None,
        ui.high_contrast,
    );
    let start = ((area.y - origin).max(0) / g::ROW_HEIGHT) as usize;
    let end = ((area.y + area.h - origin).max(0) / g::ROW_HEIGHT + 1) as usize;
    for i in start..end.min(count) {
        let Some(result) = ui.settings_result(i) else {
            continue;
        };
        let r = g::body_for(ui, origin + i as i32 * g::ROW_HEIGHT, g::ROW_HEIGHT);
        if ui.pressed(Action::SettingsResult(i)) {
            c.round_rect(r.inset(3), 18, INK, 12);
        }
        let (name, owner) = if result & 0x8000 != 0 {
            let Some(id) = ui.installed_app(usize::from(result & 0x7fff)) else {
                continue;
            };
            application_icon(c, ui, Rect::new(40, r.y + 10, 44, 44), id, false, None);
            (
                ui.app_label(id),
                ui.language()
                    .choose("Applications · Confidentialité", "Apps · Privacy"),
            )
        } else {
            let e = &ENTRIES[usize::from(result)];
            round_button(c, Rect::new(40, r.y + 12, 40, 40), e.icon, MINT, false);
            (
                e.name(ui.language()),
                e.page
                    .map_or(ui.language().choose("Paramètres", "Settings"), |p| {
                        p.title(ui.language())
                    }),
            )
        };
        fitted(c, 100, r.y + 10, 304, name, Font::Label, INK);
        fitted(c, 100, r.y + 38, 304, owner, Font::Small, SECONDARY);
        arrow(c, r);
        if i + 1 < count {
            separator(c, r);
        }
    }
}
