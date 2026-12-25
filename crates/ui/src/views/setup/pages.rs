//! Stateless page bodies. Sensitive contents are drawn only for the active route.
use super::*;

pub(super) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    now: u64,
    b: crate::Backdrop<'_>,
    page: Page,
    live: bool,
) {
    let s = &ui.system;
    let language = page.settings.language;
    let tr = |fr, en| language.choose(fr, en);
    let title = match page.stage {
        Stage::Welcome => tr("Bienvenue", "Welcome"),
        Stage::Language => tr("Votre langue", "Your language"),
        Stage::Keyboard => tr("Votre clavier", "Your keyboard"),
        Stage::TimeZone => tr("Heure et région", "Time and region"),
        Stage::Method => tr("Votre schéma personnel", "Your personal pattern"),
        Stage::Authenticate => tr("Confirmez votre accès", "Confirm your access"),
        Stage::RecoveryInput => tr("Clé de récupération", "Recovery key"),
        Stage::Credential if page.purpose == Purpose::Unlock => tr("Déverrouiller", "Unlock"),
        Stage::Credential if page.method == Method::Pattern => {
            tr("Tracez votre schéma", "Draw your pattern")
        }
        Stage::Credential => tr("Créez votre code", "Create your code"),
        Stage::Confirm if page.method == Method::Pattern => {
            tr("Rejouez votre schéma", "Repeat your pattern")
        }
        Stage::Confirm => tr("Confirmez votre code", "Confirm your code"),
        Stage::Creating => tr("Protection du téléphone", "Protecting your device"),
        Stage::Recovery => tr("Votre clé de secours", "Your recovery key"),
        Stage::RecoveryConfirm => tr("Vérifiez votre copie", "Check your copy"),
        Stage::Account if page.purpose == Purpose::Install && !s.cloud_available => {
            tr("Votre espace", "Your space")
        }
        Stage::Account => {
            if page.account_page == AccountPage::Register {
                tr("Créer mon adresse OGEN", "Create my OGEN address")
            } else {
                "OGEN Cloud"
            }
        }
        Stage::EndSession => tr("Terminer cette session ?", "End this session?"),
        Stage::Finishing => tr("Tout se met en place", "Getting everything ready"),
    };
    if page.purpose != Purpose::Terminal {
        centered_fitted(c, Rect::new(32, 146, 416, 64), title, Font::Heading, INK);
    }
    match page.stage {
        Stage::Welcome => {
            visuals::emblem(
                c,
                ui,
                b,
                g::welcome_hero(),
                visuals::Emblem::Identity("OGEN"),
                now,
            );
            choice(
                c,
                ui,
                b,
                g::welcome_option(0),
                tr("Animations réduites", "Reduce motion"),
                page.settings.reduced_motion,
                Icon::Motion,
            );
            choice(
                c,
                ui,
                b,
                g::welcome_option(1),
                tr("Contraste renforcé", "Increase contrast"),
                page.settings.high_contrast,
                Icon::Sun,
            );
        }
        Stage::Language => {
            visuals::option(
                c,
                ui,
                b,
                g::method_row(0),
                visuals::OptionCard {
                    title: "Français",
                    detail: "Bonjour.",
                    icon: Icon::Message,
                    selected: page.settings.language == Language::French,
                },
            );
            visuals::option(
                c,
                ui,
                b,
                g::method_row(1),
                visuals::OptionCard {
                    title: "English",
                    detail: "Hello.",
                    icon: Icon::Message,
                    selected: page.settings.language == Language::English,
                },
            );
            visuals::emblem(
                c,
                ui,
                b,
                Rect::new(176, 490, 128, 128),
                visuals::Emblem::Identity(if page.settings.language == Language::French {
                    "FR"
                } else {
                    "EN"
                }),
                now,
            );
        }
        Stage::Keyboard => {
            choice(
                c,
                ui,
                b,
                g::keyboard_row(0),
                "AZERTY",
                page.settings.keyboard == KeyboardLayout::Azerty,
                Icon::Grid,
            );
            choice(
                c,
                ui,
                b,
                g::keyboard_row(1),
                "QWERTY",
                page.settings.keyboard == KeyboardLayout::Qwerty,
                Icon::Grid,
            );
            Material::Inset.paint(c, g::KEYBOARD_SAMPLE, 25, Some(b), ui.high_contrast);
            text_field(
                c,
                ui,
                g::KEYBOARD_SAMPLE,
                &s.sample,
                tr("Essayez votre clavier", "Try your keyboard"),
                now,
                live,
            );
        }
        Stage::TimeZone => {
            if !ui.keyboard.visible() {
                Material::Card.paint(c, g::CLOCK_FORMAT, 20, Some(b), ui.high_contrast);
                fitted(
                    c,
                    48,
                    564,
                    320,
                    tr("Format 24 heures", "24-hour time"),
                    Font::Caption,
                    INK,
                );
                toggle(c, 378, 560, page.settings.hour_24, MINT);
            }
            Material::Inset.paint(c, g::INPUT, 28, Some(b), ui.high_contrast);
            text_field(
                c,
                ui,
                g::INPUT,
                &s.zone_query,
                tr("Rechercher une ville", "Search a city"),
                now,
                live,
            );
            let viewport = g::zone_viewport_at(ui.keyboard.progress(now));
            let clip = c.clip();
            c.clip_content(viewport);
            let offset = s.zones.scroll.offset();
            let first = (offset / 46) as usize;
            for i in first..(first + (viewport.h / 46) as usize + 2).min(s.zones.len()) {
                let Some(zone) = s.zones.get(i) else { continue };
                let r = g::zone(i, offset);
                if zone == page.settings.timezone {
                    c.round_rect(r.inset(2), 18, INK, 12);
                }
                let label = city(zone.name());
                fitted(c, r.x + 12, r.y + 14, 356, label.as_str(), Font::Body, INK);
                if zone == page.settings.timezone {
                    icons::draw(c, Icon::Check, 412, r.y + 12, 20, MINT);
                }
            }
            if s.zones.len() == 0 {
                c.centered(
                    viewport,
                    tr("Aucune ville trouvée", "No cities found"),
                    Font::Caption,
                    SECONDARY,
                );
            }
            c.set_clip(clip);
            let max = s.zones.max(viewport);
            if max > 0 {
                let height = (viewport.h * viewport.h / (max + viewport.h)).max(24);
                c.round_rect(
                    Rect::new(
                        446,
                        viewport.y + (viewport.h - height) * offset / max,
                        2,
                        height,
                    ),
                    1,
                    SECONDARY,
                    110,
                );
            }
            fitted(
                c,
                32,
                210,
                416,
                local_time(ui, page).as_str(),
                Font::Caption,
                MINT,
            );
        }
        Stage::Method => {
            visuals::option(
                c,
                ui,
                b,
                g::method_row(0),
                visuals::OptionCard {
                    title: tr("Schéma de déverrouillage", "Unlock pattern"),
                    detail: tr(
                        "Votre geste entre neuf points",
                        "Your gesture across nine dots",
                    ),
                    icon: Icon::Grid,
                    selected: page.method == Method::Pattern,
                },
            );
            visuals::emblem(
                c,
                ui,
                b,
                Rect::new(178, 398, 124, 124),
                visuals::Emblem::Protection,
                now,
            );
            c.centered(
                Rect::new(32, 614, 416, 30),
                tr(
                    "Votre accès reste local et chiffré.",
                    "Your access stays local and encrypted.",
                ),
                Font::Caption,
                SECONDARY,
            );
        }
        Stage::Authenticate | Stage::Credential | Stage::Confirm => {
            if page.purpose == Purpose::Terminal && ui.terminal_review_expired() {
                centered_fitted(
                    c,
                    Rect::new(32, 222, 416, 58),
                    tr("Demande expirée", "Request expired"),
                    Font::Heading,
                    INK,
                );
                centered_fitted(
                    c,
                    Rect::new(32, 286, 416, 40),
                    tr(
                        "Utilisez Retour pour revenir au Terminal.",
                        "Use Back to return to Terminal.",
                    ),
                    Font::Body,
                    SECONDARY,
                );
                return;
            }
            credential(c, ui, now, b, page.method, live, true);
            if live && page.purpose == Purpose::Terminal {
                super::super::terminal::review(c, ui);
            }
            if page.purpose == Purpose::Unlock {
                c.centered(
                    g::RECOVER,
                    tr("Utiliser ma clé de récupération", "Use my recovery key"),
                    Font::Caption,
                    SECONDARY,
                );
            }
        }
        Stage::Recovery => {
            c.centered(
                Rect::new(32, 214, 416, 30),
                tr(
                    "À conserver hors de cet appareil",
                    "Keep outside this device",
                ),
                Font::Caption,
                SECONDARY,
            );
            for i in 0..12 {
                let rect = Rect::new(40 + (i % 3) * 136, 262 + (i / 3) * 58, 128, 50);
                Material::Inset.paint(c, rect, 16, Some(b), ui.high_contrast);
                let mut number = Text::default();
                use core::fmt::Write;
                let _ = write!(number, "{:02}", i + 1);
                c.text(rect.x + 10, rect.y + 5, number.as_str(), Font::Small, MUTED);
                let bytes = if live {
                    s.recovery
                        .as_bytes()
                        .get(i as usize * 6..i as usize * 6 + 6)
                        .unwrap_or(&[])
                } else {
                    &[]
                };
                c.centered(
                    Rect::new(rect.x, rect.y + 20, rect.w, 27),
                    core::str::from_utf8(bytes).unwrap_or(""),
                    Font::Body,
                    INK,
                );
            }
            c.centered(
                Rect::new(24, 530, 432, 30),
                tr(
                    "Une copie privée. Aucun envoi au Cloud.",
                    "A private copy. Never sent to the Cloud.",
                ),
                Font::Caption,
                SECONDARY,
            );
            c.centered(
                Rect::new(24, 566, 432, 30),
                tr(
                    "Elle permet de retrouver votre accès.",
                    "It lets you recover your access.",
                ),
                Font::Caption,
                SECONDARY,
            );
        }
        Stage::RecoveryConfirm | Stage::RecoveryInput => {
            c.centered(
                Rect::new(24, 220, 432, 34),
                if page.stage == Stage::RecoveryConfirm {
                    tr(
                        "Saisissez les 6 derniers caractères.",
                        "Enter the last 6 characters.",
                    )
                } else {
                    tr(
                        "Saisissez les 72 caractères de la clé.",
                        "Enter the 72-character recovery key.",
                    )
                },
                Font::Caption,
                SECONDARY,
            );
            Material::Inset.paint(c, g::SECRET_INPUT, 28, Some(b), ui.high_contrast);
            dots(c, if live { s.input.as_bytes().len() } else { 0 }, 306);
        }
        Stage::Account => {
            if page.account_page == AccountPage::Choices {
                if matches!(s.session, gen_system::account::Session::Account(_)) {
                    choice(
                        c,
                        ui,
                        b,
                        g::row(0),
                        tr("Me déconnecter", "Sign out"),
                        false,
                        Icon::People,
                    );
                } else {
                    visuals::emblem(
                        c,
                        ui,
                        b,
                        Rect::new(188, 222, 104, 104),
                        visuals::Emblem::Local,
                        now,
                    );
                }
                choice(
                    c,
                    ui,
                    b,
                    g::row(1),
                    if s.cloud_available {
                        tr("Me connecter", "Sign in")
                    } else {
                        tr("Connexion · bientôt", "Sign in · coming soon")
                    },
                    false,
                    Icon::Cloud,
                );
                choice(
                    c,
                    ui,
                    b,
                    g::row(2),
                    if s.cloud_available {
                        tr("Créer mon adresse OGEN", "Create my OGEN address")
                    } else {
                        tr("Création · bientôt", "Create account · coming soon")
                    },
                    false,
                    Icon::Plus,
                );
                c.centered(
                    Rect::new(24, 510, 432, 30),
                    tr(
                        "Sans compte : les données des apps sont temporaires.",
                        "Without an account, app data is temporary.",
                    ),
                    Font::Small,
                    SECONDARY,
                );
                c.centered(
                    Rect::new(24, 546, 432, 30),
                    tr(
                        "Vos réglages restent enregistrés.",
                        "Your settings are saved.",
                    ),
                    Font::Caption,
                    SECONDARY,
                );
                if page.purpose == Purpose::Account
                    && s.session == gen_system::account::Session::Guest
                {
                    Material::Card.paint(c, g::SESSION_END, 20, Some(b), ui.high_contrast);
                    c.centered(
                        g::SESSION_END,
                        tr("Terminer la session temporaire", "End temporary session"),
                        Font::Caption,
                        INK,
                    );
                }
            } else {
                Material::Inset.paint(c, g::INPUT, 28, Some(b), ui.high_contrast);
                if page.account_page == AccountPage::Code {
                    dots(c, if live { s.input.as_bytes().len() } else { 0 }, 272);
                } else {
                    text_field(
                        c,
                        ui,
                        g::INPUT,
                        &s.account_name,
                        tr("Votre identifiant", "Your username"),
                        now,
                        live,
                    );
                }
                c.centered(
                    Rect::new(32, 308, 416, 30),
                    "@ogen-technologies.com",
                    Font::Caption,
                    SECONDARY,
                );
                c.centered(
                    Rect::new(24, 348, 432, 30),
                    if page.account_page == AccountPage::Code {
                        tr("Code reçu par e-mail", "Code received by email")
                    } else if page.account_page == AccountPage::Register {
                        tr(
                            "Compte lié à votre clé locale.",
                            "Account bound to your local key.",
                        )
                    } else {
                        tr(
                            "Confirmez avec votre clé locale.",
                            "Authenticate with your local key.",
                        )
                    },
                    Font::Caption,
                    SECONDARY,
                );
            }
        }
        Stage::EndSession => {
            icons::draw(c, Icon::Lock, 208, 270, 64, MINT);
            c.centered(
                Rect::new(24, 370, 432, 36),
                if s.session == gen_system::account::Session::Guest {
                    tr(
                        "Les données temporaires seront effacées.",
                        "Temporary data will be erased.",
                    )
                } else {
                    tr(
                        "Vos données chiffrées seront conservées.",
                        "Your encrypted data will be kept.",
                    )
                },
                Font::Caption,
                INK,
            );
            c.centered(
                Rect::new(24, 416, 432, 36),
                tr(
                    "Vos réglages restent enregistrés.",
                    "Your settings are saved.",
                ),
                Font::Caption,
                SECONDARY,
            );
        }
        Stage::Creating | Stage::Finishing => {
            visuals::emblem(
                c,
                ui,
                b,
                Rect::new(128, 286, 224, 224),
                visuals::Emblem::Working,
                now,
            );
            c.centered(
                Rect::new(32, 552, 416, 34),
                if page.stage == Stage::Creating {
                    tr(
                        "Création du coffre chiffré",
                        "Creating your encrypted vault",
                    )
                } else {
                    tr("Enregistrement de vos choix", "Saving your choices")
                },
                Font::Caption,
                SECONDARY,
            );
        }
    }
}

/// The same bounded tools are hosted by setup and the continuous lock surface.
pub(super) fn credential(
    c: &mut Canvas<'_>,
    ui: &UiState,
    now: u64,
    b: crate::Backdrop<'_>,
    method: Method,
    live: bool,
    surface: bool,
) {
    let s = &ui.system;
    let tr = |fr, en| s.settings.language.choose(fr, en);
    if method == Method::Pattern {
        pattern::draw(c, ui, now, live);
    } else if method == Method::Pin {
        if surface {
            Material::Inset.paint(
                c,
                Rect::new(96, 236, 288, 48),
                24,
                Some(b),
                ui.high_contrast,
            );
        }
        dots(c, if live { s.input.as_bytes().len() } else { 0 }, 268);
        if !live || s.input.as_bytes().is_empty() {
            c.centered(
                Rect::new(32, 244, 416, 40),
                tr("8 à 12 chiffres", "8 to 12 digits"),
                Font::Caption,
                SECONDARY,
            );
        }
        for i in 0..12 {
            let r = g::pin(i);
            Material::Key.paint(c, r, 36, Some(b), ui.high_contrast);
            if live && s.pressed(r) {
                c.round_rect(r, 36, INK, 28);
            }
            match i {
                9 => icons::draw(c, Icon::Close, r.x + 24, r.y + 20, 24, SECONDARY),
                11 => icons::draw(c, Icon::Backspace, r.x + 24, r.y + 20, 24, SECONDARY),
                _ => {
                    let bytes = [if i == 10 { b'0' } else { b'1' + i as u8 }];
                    c.centered(
                        r,
                        core::str::from_utf8(&bytes).unwrap_or(""),
                        Font::Title,
                        INK,
                    );
                }
            }
        }
    } else {
        dots(c, if live { s.input.as_bytes().len() } else { 0 }, 280);
    }
}
