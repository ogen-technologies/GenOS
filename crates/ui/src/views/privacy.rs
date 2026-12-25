//! Registry-backed privacy views. Every application control carries a stable
//! AppId; global protections have a separate, explicitly named page.
use super::*;
use crate::{PrivacyPage, layout::privacy as geometry, view_model as vm};
use core::fmt::Write;
use gen_policy::Mode;

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Deny => "Refusé",
        Mode::Once => "Une seule utilisation",
        Mode::Foreground => "Pendant l’utilisation",
        Mode::Always => "Toujours autorisé",
    }
}
fn app_hero(c: &mut Canvas<'_>, ui: &UiState, shell: &Shell, id: AppId) {
    Material::Card.paint(c, geometry::HERO, 24, None, ui.high_contrast);
    let Some(app) = shell.applications().get(id) else {
        return;
    };
    application_icon(
        c,
        ui,
        Rect::new(geometry::x(40), 162, 56, 56),
        id,
        false,
        None,
    );
    fitted(
        c,
        geometry::x(112),
        164,
        268,
        ui.app_label(app.id),
        Font::Title,
        INK,
    );
    fitted(
        c,
        geometry::x(112),
        199,
        268,
        app.manifest.bundle.as_str(),
        Font::Small,
        MUTED,
    );
}
fn section(c: &mut Canvas<'_>, label_text: &str, count: usize) {
    c.text(geometry::x(26), 247, label_text, Font::Small, SECONDARY);
    label(
        c,
        geometry::x(422),
        247,
        format_args!("{count}"),
        Font::Small,
        MINT,
    );
}
fn arrow(c: &mut Canvas<'_>, row: Rect) {
    icons::draw(c, Icon::Arrow, row.x + row.w - 35, row.y + 29, 18, MUTED);
}
fn separator(c: &mut Canvas<'_>, row: Rect) {
    c.round_rect(
        Rect::new(row.x + 80, row.y + row.h - 1, row.w - 100, 1),
        0,
        INK,
        14,
    );
}
fn scroll_indicator(
    c: &mut Canvas<'_>,
    ui: &UiState,
    page: PrivacyPage,
    count: usize,
    offset: i32,
) {
    let area = geometry::viewport_for(ui, page);
    let max = geometry::scroll_max(area, count);
    if max == 0 {
        return;
    }
    let height = (area.h * area.h / (area.h + max)).max(28);
    let y = area.y + (area.h - height) * offset / max;
    c.round_rect(Rect::new(geometry::x(461), y, 3, height), 1, SECONDARY, 140);
}

pub(super) fn privacy(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    route: crate::navigation::Route,
) {
    let page = route.privacy;
    title(
        c,
        ui,
        match page {
            PrivacyPage::Applications => ui.tr("Confidentialité"),
            PrivacyPage::Application(_) => ui.tr("Accès de l’application"),
            PrivacyPage::Connections(_) => ui.tr("Connexions de l’app"),
            PrivacyPage::Permission(..) => ui.tr("Autorisation"),
            PrivacyPage::System => ui.tr("Protections système"),
        },
    );
    if matches!(page, PrivacyPage::Applications | PrivacyPage::System) {
        // The emergency control is global and only belongs on global pages.
        round_button(c, geometry::EMERGENCY, Icon::Shield, RED, false);
    }
    if let PrivacyPage::Permission(id, resource) = page {
        permission(c, ui, shell, id, resource, now);
        return;
    }
    if let PrivacyPage::Connections(id) = page {
        connections(c, ui, shell, id, route.scroll);
        return;
    }
    let count = match page {
        PrivacyPage::Applications => ui.privacy.count,
        PrivacyPage::Application(id) => shell.applications().get(id).map_or(0, |r| {
            gen_policy::Resource::ALL
                .into_iter()
                .filter(|resource| r.manifest.permissions.contains(*resource))
                .count()
                + usize::from(!r.builtin && r.manifest.abi == gen_app_contract::PROJECT_ABI_VERSION)
        }),
        PrivacyPage::System => gen_policy::Resource::ALL.len(),
        PrivacyPage::Permission(..) => 0,
        PrivacyPage::Connections(_) => 0,
    };
    match page {
        PrivacyPage::Applications => {
            Material::Card.paint(c, geometry::HERO, 24, None, ui.high_contrast);
            round_button(
                c,
                Rect::new(geometry::x(40), 162, 56, 56),
                Icon::Shield,
                MINT,
                false,
            );
            c.text(
                geometry::x(112),
                164,
                ui.tr("Protections système"),
                Font::Label,
                INK,
            );
            c.text(
                geometry::x(112),
                194,
                if shell.policy().locked() {
                    ui.tr("Session verrouillée")
                } else {
                    ui.tr("Coupures communes à toutes les apps")
                },
                Font::Small,
                SECONDARY,
            );
            icons::draw(c, Icon::Arrow, geometry::x(415), 180, 18, MINT);
            section(c, ui.tr("APPLICATIONS"), count);
        }
        PrivacyPage::Application(id) => {
            app_hero(c, ui, shell, id);
            round_button(c, geometry::INTEGRATIONS, Icon::Share, MINT, false);
            section(c, ui.tr("ACCÈS DEMANDÉS"), count);
            if let Some(record) = shell.applications().get(id) {
                if record.manifest.fields.iter().any(Option::is_some) {
                    round_button(c, geometry::FIELDS, Icon::Share, MINT, false);
                    c.centered(
                        Rect::new(geometry::x(102), layout::bottom(769), 120, 22),
                        "Widgets",
                        Font::Small,
                        SECONDARY,
                    );
                }
                if !record.builtin {
                    round_button(c, geometry::UNINSTALL, Icon::Trash, RED, false);
                    c.centered(
                        Rect::new(geometry::x(258), layout::bottom(769), 120, 22),
                        ui.tr("Supprimer"),
                        Font::Small,
                        RED,
                    );
                }
            }
        }
        PrivacyPage::System => {
            Material::Card.paint(c, geometry::HERO, 24, None, ui.high_contrast);
            round_button(
                c,
                Rect::new(geometry::x(40), 162, 56, 56),
                Icon::Lock,
                LAVENDER,
                shell.policy().locked(),
            );
            c.text(
                geometry::x(112),
                164,
                if shell.policy().locked() {
                    ui.tr("Session verrouillée")
                } else {
                    ui.tr("Session ouverte")
                },
                Font::Label,
                INK,
            );
            c.text(
                geometry::x(112),
                194,
                if ui.secure_storage() {
                    ui.tr("Coffre local chiffré")
                } else {
                    ui.tr("Session temporaire")
                },
                Font::Small,
                SECONDARY,
            );
            toggle(c, 386, 177, !shell.policy().locked(), MINT);
            section(c, ui.tr("COUPURES POUR TOUTES LES APPS"), count);
        }
        _ => {}
    }
    let area = geometry::viewport_for(ui, page);
    // Keep short manifests compact; the scroll viewport remains independent of
    // the material's height so long lists use the full available screen.
    let panel_height = if count == 0 {
        208
    } else {
        count as i32 * geometry::ROW_HEIGHT
    };
    Material::Card.paint(
        c,
        Rect::new(area.x, area.y, area.w, area.h.min(panel_height)),
        24,
        None,
        ui.high_contrast,
    );
    let clip = c.clip();
    c.clip_content(area);
    for index in geometry::visible(area, count, route.scroll) {
        let row = geometry::row(index, route.scroll);
        match page {
            PrivacyPage::Applications => {
                let Some(app) = ui.privacy.order[index].and_then(|id| shell.applications().get(id))
                else {
                    continue;
                };
                application_icon(
                    c,
                    ui,
                    Rect::new(row.x + 14, row.y + 10, 56, 56),
                    app.id,
                    false,
                    None,
                );
                fitted(
                    c,
                    row.x + 86,
                    row.y + 13,
                    290,
                    ui.app_label(app.id),
                    Font::Label,
                    INK,
                );
                if !app.available() {
                    c.text(
                        row.x + 86,
                        row.y + 43,
                        ui.tr("Indisponible sur cet appareil"),
                        Font::Small,
                        MUTED,
                    );
                } else {
                    let requested = gen_policy::Resource::ALL
                        .into_iter()
                        .filter(|r| app.manifest.permissions.contains(*r))
                        .count();
                    label(
                        c,
                        row.x + 86,
                        row.y + 43,
                        format_args!(
                            "{requested} {}",
                            ui.tr(if requested == 1 {
                                "accès demandé"
                            } else {
                                "accès demandés"
                            })
                        ),
                        Font::Small,
                        SECONDARY,
                    );
                }
                arrow(c, row);
            }
            PrivacyPage::Application(id) => {
                let Some(record) = shell.applications().get(id) else {
                    continue;
                };
                let project =
                    !record.builtin && record.manifest.abi == gen_app_contract::PROJECT_ABI_VERSION;
                if project && index == 0 {
                    round_button(
                        c,
                        Rect::new(row.x + 14, row.y + 10, 56, 56),
                        Icon::Wifi,
                        MINT,
                        false,
                    );
                    fitted(
                        c,
                        row.x + 86,
                        row.y + 13,
                        290,
                        ui.tr("Connexions déclarées"),
                        Font::Label,
                        INK,
                    );
                    fitted(
                        c,
                        row.x + 86,
                        row.y + 43,
                        290,
                        ui.tr("Accès et identifiants"),
                        Font::Small,
                        SECONDARY,
                    );
                    arrow(c, row);
                    if index + 1 < count {
                        separator(c, row);
                    }
                    continue;
                }
                let Some(resource) = gen_policy::Resource::ALL
                    .into_iter()
                    .filter(|r| record.manifest.permissions.contains(*r))
                    .nth(index - usize::from(project))
                else {
                    continue;
                };
                round_button(
                    c,
                    Rect::new(row.x + 14, row.y + 10, 56, 56),
                    icons::resource_icon(resource),
                    LAVENDER,
                    false,
                );
                fitted(
                    c,
                    row.x + 86,
                    row.y + 13,
                    290,
                    ui.tr(vm::resource_name(resource)),
                    Font::Label,
                    INK,
                );
                let rule = record.subject.map(|s| shell.policy().rule(s, resource));
                let mode = rule.map_or(Mode::Deny, |r| r.mode);
                c.text(
                    row.x + 86,
                    row.y + 43,
                    ui.tr(mode_name(mode)),
                    Font::Small,
                    if mode == Mode::Deny { MUTED } else { MINT },
                );
                arrow(c, row);
            }
            PrivacyPage::System => {
                let resource = gen_policy::Resource::ALL[index];
                let blocked = shell.policy().killed(resource);
                round_button(
                    c,
                    Rect::new(row.x + 14, row.y + 10, 56, 56),
                    icons::resource_icon(resource),
                    if blocked { RED } else { MINT },
                    false,
                );
                fitted(
                    c,
                    row.x + 86,
                    row.y + 13,
                    258,
                    ui.tr(vm::resource_name(resource)),
                    Font::Label,
                    INK,
                );
                c.text(
                    row.x + 86,
                    row.y + 43,
                    if blocked {
                        ui.tr("Bloqué pour toutes les apps")
                    } else {
                        ui.tr("Selon les droits de chaque app")
                    },
                    Font::Small,
                    if blocked { RED } else { MUTED },
                );
                toggle(c, row.x + row.w - 66, row.y + 25, blocked, RED);
            }
            _ => {}
        }
        if index + 1 < count {
            separator(c, row);
        }
    }
    if count == 0 {
        icons::draw(c, Icon::Shield, geometry::x(216), area.y + 44, 48, MINT);
        c.centered(
            Rect::new(geometry::x(40), area.y + 115, 400, 32),
            ui.tr("Aucun accès demandé"),
            Font::Body,
            INK,
        );
    }
    c.set_clip(clip);
    scroll_indicator(c, ui, page, count, route.scroll);
}

fn connections(c: &mut Canvas<'_>, ui: &UiState, shell: &Shell, id: AppId, offset: i32) {
    app_hero(c, ui, shell, id);
    let projection = ui
        .project_connections()
        .filter(|p| p.request.application == id);
    let count = projection.map_or(0, |p| p.items.iter().flatten().count());
    let busy = ui.project_connections_busy();
    let error = ui.project_connections_error();
    fitted(
        c,
        geometry::x(26),
        247,
        430,
        if busy {
            ui.tr("Chargement des connexions…")
        } else if error.is_some() {
            ui.tr("Configuration à actualiser. Réessayez.")
        } else {
            ui.tr("Destinations déclarées par l’application")
        },
        Font::Small,
        if error.is_some() { RED } else { SECONDARY },
    );
    let page = PrivacyPage::Connections(id);
    let area = geometry::viewport_for(ui, page);
    Material::Card.paint(
        c,
        Rect::new(
            area.x,
            area.y,
            area.w,
            area.h.min(if count == 0 {
                208
            } else {
                count as i32 * geometry::ROW_HEIGHT
            }),
        ),
        24,
        None,
        ui.high_contrast,
    );
    let clip = c.clip();
    c.clip_content(area);
    if count == 0 {
        if busy {
            for index in 0..3 {
                let row = geometry::row(index, 0);
                c.round_rect(Rect::new(row.x + 24, row.y + 18, 188, 12), 6, SECONDARY, 36);
                c.round_rect(Rect::new(row.x + 24, row.y + 42, 282, 10), 5, SECONDARY, 22);
            }
        } else {
            icons::draw(
                c,
                Icon::Wifi,
                area.x + area.w / 2 - 24,
                area.y + 32,
                48,
                MINT,
            );
            c.centered(
                Rect::new(area.x + 12, area.y + 100, area.w - 24, 32),
                if error.is_some() {
                    ui.tr("Connexions indisponibles")
                } else {
                    ui.tr("Aucune connexion déclarée")
                },
                Font::Label,
                INK,
            );
            c.centered(
                Rect::new(area.x + 12, area.y + 136, area.w - 24, 44),
                if error.is_some() {
                    ui.tr("Actualisez la fiche pour réessayer.")
                } else {
                    ui.tr("Aucun identifiant n’est nécessaire ici.")
                },
                Font::Small,
                SECONDARY,
            );
        }
    } else if let Some(projection) = projection {
        for index in geometry::visible(area, count, offset) {
            let Some(entry) = projection.items[index] else {
                continue;
            };
            let row = geometry::row(index, offset);
            let enabled = entry.credential.is_some() && !busy;
            round_button(
                c,
                Rect::new(row.x + 14, row.y + 12, 48, 48),
                if entry.credential.is_some() {
                    Icon::Lock
                } else {
                    Icon::Wifi
                },
                if enabled { MINT } else { MUTED },
                false,
            );
            fitted(
                c,
                row.x + 80,
                row.y + 8,
                300,
                entry.name.as_str(),
                Font::Label,
                INK,
            );
            fitted(
                c,
                row.x + 80,
                row.y + 32,
                300,
                entry.host.as_str(),
                Font::Small,
                SECONDARY,
            );
            let description = match entry.credential {
                Some(gen_app_contract::project_credentials::Kind::Basic) => {
                    ui.tr("Identifiant et mot de passe")
                }
                Some(gen_app_contract::project_credentials::Kind::Bearer) => {
                    ui.tr("Jeton d’accès protégé")
                }
                None if entry.requires_credential && !entry.tls => {
                    ui.tr("TLS requis pour configurer l’accès")
                }
                None if entry.requires_credential => {
                    ui.tr("Format d’identifiant non pris en charge")
                }
                None => ui.tr("Sans identifiant à configurer"),
            };
            fitted(
                c,
                row.x + 80,
                row.y + 53,
                300,
                description,
                Font::Small,
                if enabled { MINT } else { MUTED },
            );
            if enabled {
                arrow(c, row);
            }
            if index + 1 < count {
                separator(c, row);
            }
        }
    }
    c.set_clip(clip);
    for (rect,word,available)in [(geometry::connection_previous(),ui.tr("Précédent"),projection.is_some_and(|p|matches!(p.request.command,gen_app_contract::project_connections::Command::List{page}if page>0))),
        (geometry::connection_refresh(),ui.tr("Actualiser"),true),
        (geometry::connection_next(),ui.tr("Suivant"),projection.is_some_and(|p|matches!(p.request.command,gen_app_contract::project_connections::Command::List{page}if page+1<p.page_count)))]{
        if available{Material::Control.paint(c,rect,16,None,ui.high_contrast);c.centered(rect,word,Font::Small,if busy{MUTED}else{INK});}
    }
    if let Some(projection) = projection
        && projection.page_count > 1
        && let gen_app_contract::project_connections::Command::List { page } =
            projection.request.command
    {
        let mut text = Text::default();
        let _ = write!(text, "{} / {}", page + 1, projection.page_count);
        c.centered(
            Rect::new(geometry::x(184), layout::bottom(766), 112, 24),
            text.as_str(),
            Font::Small,
            SECONDARY,
        );
    }
    scroll_indicator(c, ui, page, count, offset);
}

fn permission(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    id: AppId,
    resource: gen_policy::Resource,
    now: u64,
) {
    app_hero(c, ui, shell, id);
    let Some(record) = shell.applications().get(id) else {
        return;
    };
    let Some(subject) = record
        .subject
        .filter(|_| record.manifest.permissions.contains(resource))
    else {
        return;
    };
    let rule = shell.policy().rule(subject, resource);
    icons::draw(
        c,
        icons::resource_icon(resource),
        geometry::x(30),
        252,
        28,
        LAVENDER,
    );
    fitted(
        c,
        geometry::x(74),
        253,
        365,
        ui.tr(vm::resource_name(resource)),
        Font::Title,
        INK,
    );
    let (status, color) = vm::app_status(shell, subject, resource, now / 1000);
    c.text(geometry::x(74), 292, ui.tr(status), Font::Small, color);
    for (index, mode) in geometry::MODES.into_iter().enumerate() {
        let row = geometry::mode(index);
        let active = rule.mode == mode;
        Material::Card.paint(c, row, 24, None, ui.high_contrast);
        if active {
            c.round_rect(row, 24, MINT, 16);
        }
        c.circle(
            row.x + 30,
            row.y + 32,
            12,
            MINT,
            if active { 210 } else { 18 },
        );
        if active {
            c.circle(row.x + 30, row.y + 32, 5, DEEP, 255);
        }
        c.text(
            row.x + 60,
            row.y + 20,
            if mode == Mode::Deny {
                ui.tr("Ne pas autoriser")
            } else {
                mode_name(mode)
            },
            Font::Label,
            if active { MINT } else { INK },
        );
        icons::draw(
            c,
            match mode {
                Mode::Deny => Icon::Close,
                Mode::Once => Icon::Star,
                Mode::Foreground => Icon::Home,
                Mode::Always => Icon::Shield,
            },
            row.x + row.w - 44,
            row.y + 22,
            20,
            if active { MINT } else { MUTED },
        );
    }
    c.text(
        geometry::x(26),
        622,
        ui.tr("DURÉE DU PROCHAIN ACCORD"),
        Font::Small,
        SECONDARY,
    );
    for (index, (seconds, name)) in geometry::DURATIONS.into_iter().enumerate() {
        let r = geometry::duration(index);
        let selected = ui.duration == seconds;
        c.circle(
            r.x + r.w / 2,
            r.y + 24,
            24,
            MINT,
            if selected { 50 } else { 12 },
        );
        if seconds == 0 {
            icons::draw(
                c,
                Icon::Shield,
                r.x + r.w / 2 - 10,
                r.y + 14,
                20,
                if selected { MINT } else { SECONDARY },
            );
        } else {
            c.centered(
                Rect::new(r.x, r.y + 13, r.w, 25),
                name,
                Font::Small,
                if selected { MINT } else { SECONDARY },
            );
        }
        if seconds == 0 {
            c.centered(
                Rect::new(r.x - 6, r.y + 49, r.w + 12, 22),
                name,
                Font::Small,
                if selected { MINT } else { MUTED },
            );
        }
    }
    if let Some(deadline) = rule.expires_at {
        label(
            c,
            geometry::x(26),
            layout::bottom(730),
            format_args!(
                "{}: {} s",
                ui.tr("Autorisation restante"),
                deadline.saturating_sub(now / 1000)
            ),
            Font::Small,
            SECONDARY,
        );
    }
}
