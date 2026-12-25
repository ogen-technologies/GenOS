use super::*;
use core::fmt::Write;
use gen_policy::Resource;
fn frame(c: &mut Canvas<'_>, ui: &UiState, b: crate::Backdrop<'_>, title: &str, caption: &str) {
    glass(c, layout::PANEL, b, ui.high_contrast);
    fitted(c, 36, 198, 280, caption, Font::Small, MINT);
    fitted(c, 36, 244, 408, title, Font::Title, INK);
    round_button(
        c,
        layout::close(Modal::Account),
        Icon::Close,
        SECONDARY,
        false,
    );
}
fn store_frame(
    c: &mut Canvas<'_>,
    ui: &UiState,
    b: crate::Backdrop<'_>,
    title: &str,
    caption: &str,
) -> layout::store::StoreLayout {
    let l = ui.store_layout();
    glass(c, l.panel, b, ui.high_contrast);
    fitted(
        c,
        l.caption.x,
        l.caption.y + 14,
        l.caption.w,
        caption,
        Font::Small,
        MINT,
    );
    fitted(c, l.title.x, l.title.y, l.title.w, title, Font::Title, INK);
    back_button(c, l.close, false);
    l
}
fn store_detail(c: &mut Canvas<'_>, ui: &UiState, b: crate::Backdrop<'_>) {
    use gen_app_contract::store::Availability;
    let Some(item) = ui.store_listing() else {
        return;
    };
    let l = store_frame(c, ui, b, item.name.as_str(), "APPLICATION");
    application_icon(
        c,
        ui,
        Rect::new(l.body_x, l.bundle_y + 12, 64, 64),
        item.id,
        false,
        Some(b),
    );
    let mut version = Text::default();
    let _ = write!(version, "Version {}", item.version);
    fitted(
        c,
        l.body_x + 80,
        l.bundle_y + 24,
        l.body_width - 80,
        version.as_str(),
        Font::Label,
        INK,
    );
    let state = ui.store_availability(item);
    let status = match state {
        Availability::Installable => "Disponible pour cet appareil",
        Availability::Installed { .. } => "Déjà installée",
        Availability::UpdateAvailable { .. } => "Mise à jour disponible",
        Availability::Conflict { .. } => "Version différente, installation indisponible",
    };
    fitted(
        c,
        l.body_x + 80,
        l.bundle_y + 54,
        l.body_width - 80,
        status,
        Font::Small,
        SECONDARY,
    );
    paragraph(
        c,
        Rect::new(
            l.body_x,
            l.bundle_y + 106,
            l.body_width,
            (l.hint_y - l.bundle_y - 118).max(0),
        ),
        item.description.as_str(),
        Font::Body,
        INK,
    );
    let primary = ui.store_detail_action(false);
    if primary.is_some() {
        round_button(
            c,
            l.install,
            if matches!(state, Availability::Installed { .. }) {
                Icon::Arrow
            } else {
                Icon::Cloud
            },
            if ui.store_busy { MUTED } else { MINT },
            !ui.store_busy,
        );
        centered_fitted(
            c,
            Rect::new(l.install.x - 42, l.footer_label_y, 148, 24),
            match state {
                Availability::Installed { .. } => "Ouvrir",
                Availability::UpdateAvailable { .. } => "Mettre à jour",
                _ => "Installer",
            },
            Font::Small,
            INK,
        );
    }
    if ui.store_detail_action(true).is_some() {
        round_button(
            c,
            l.approve,
            Icon::Close,
            if ui.store_busy { MUTED } else { RED },
            false,
        );
        centered_fitted(
            c,
            Rect::new(l.approve.x - 44, l.footer_label_y, 152, 24),
            "Désinstaller",
            Font::Small,
            INK,
        );
    }
}
pub fn modal(c: &mut Canvas<'_>, ui: &UiState, shell: &Shell, now: u64, b: crate::Backdrop<'_>) {
    modal_content(c, ui, shell, ui.modal, now, b);
}
pub(super) fn modal_content(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    modal: Option<Modal>,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    modal_at(
        c,
        ui,
        shell,
        modal,
        now,
        b,
        ui.list_scroll_offset(),
        ui.store_page,
    );
}
#[allow(clippy::too_many_arguments)]
pub(super) fn modal_at(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    modal: Option<Modal>,
    now: u64,
    b: crate::Backdrop<'_>,
    offset: i32,
    store_page: usize,
) {
    match modal {
        Some(Modal::Notifications) => super::notifications::draw(c, ui, b, offset),
        Some(Modal::Communication) => communication::draw(c, ui, now, b),
        Some(Modal::Unlock) => super::lock_screen(c, ui, now, b),
        Some(Modal::InstalledApps) => {
            frame(
                c,
                ui,
                b,
                ui.tr("Applications"),
                ui.tr("INSTALLÉES SUR CET APPAREIL"),
            );
            round_button(
                c,
                Rect::new(328, 184, 44, 44),
                Icon::Cloud,
                if ui.secure_storage() { MINT } else { MUTED },
                false,
            );
            lists::applications(c, ui, b, offset);
        }
        Some(Modal::ConfirmUninstall(id)) => {
            let l = store_frame(
                c,
                ui,
                b,
                ui.tr("Supprimer l’application"),
                ui.tr("DÉSINSTALLATION"),
            );
            centered_fitted(
                c,
                Rect::new(l.body_x, l.bundle_y + 70, l.body_width, 50),
                ui.app_label(id),
                Font::Title,
                INK,
            );
            let project = ui.catalog_item(id).is_some_and(|i| i.project);
            centered_fitted(
                c,
                Rect::new(l.body_x, l.bundle_y + 140, l.body_width, 48),
                if project {
                    ui.tr("Choisissez le devenir de ses données.")
                } else {
                    ui.tr("Ses données locales seront supprimées.")
                },
                Font::Caption,
                SECONDARY,
            );
            if project {
                for erase in [false, true] {
                    let row = l.project_remove_choice(erase);
                    Material::Control.paint(c, row, 16, None, ui.high_contrast);
                    icons::draw(
                        c,
                        if erase { Icon::Trash } else { Icon::Note },
                        row.x + 18,
                        row.y + 20,
                        24,
                        if erase { RED } else { MINT },
                    );
                    fitted(
                        c,
                        row.x + 60,
                        row.y + 10,
                        row.w - 76,
                        if erase {
                            ui.tr("Tout effacer")
                        } else {
                            ui.tr("Conserver les données")
                        },
                        Font::Label,
                        if erase { RED } else { INK },
                    );
                    fitted(
                        c,
                        row.x + 60,
                        row.y + 36,
                        row.w - 76,
                        if erase {
                            ui.tr("Application et données")
                        } else {
                            ui.tr("Application seulement")
                        },
                        Font::Small,
                        SECONDARY,
                    );
                }
            } else {
                round_button(c, l.confirm_remove(), Icon::Close, RED, true);
            }
        }
        Some(Modal::AppFields(id)) => {
            frame(
                c,
                ui,
                b,
                ui.app_label(id),
                ui.tr("DONNÉES POUR VOS WIDGETS"),
            );
            lists::fields(c, ui, shell, Some(id), false, offset);
        }
        Some(Modal::Store) => {
            let l = store_frame(
                c,
                ui,
                b,
                "G-Store",
                if ui.store_busy {
                    ui.tr("CHARGEMENT SÉCURISÉ")
                } else {
                    ui.tr("APPLICATIONS")
                },
            );
            round_button(
                c,
                l.refresh,
                Icon::Refresh,
                if ui.store_busy { MUTED } else { MINT },
                false,
            );
            if !ui.store_busy {
                for (i, item) in ui
                    .store
                    .items
                    .iter()
                    .flatten()
                    .skip(store_page * l.rows)
                    .take(l.rows)
                    .enumerate()
                {
                    let r = l.row(i);
                    application_icon(
                        c,
                        ui,
                        Rect::new(r.x + 2, r.y, 44, 44),
                        item.id,
                        false,
                        Some(b),
                    );
                    fitted(
                        c,
                        r.x + 62,
                        r.y + 2,
                        r.w - 68,
                        item.name.as_str(),
                        Font::Label,
                        INK,
                    );
                    use gen_app_contract::store::Availability;
                    let state = match ui.store_availability(item) {
                        Availability::Installable => "Disponible",
                        Availability::Installed { .. } => "Installée",
                        Availability::UpdateAvailable { .. } => "Mise à jour disponible",
                        Availability::Conflict { .. } => "Version différente",
                    };
                    fitted(
                        c,
                        r.x + 62,
                        r.y + 30,
                        r.w - 68,
                        state,
                        Font::Small,
                        SECONDARY,
                    );
                }
                if ui.store.items.iter().all(Option::is_none) {
                    c.text(
                        l.body_x,
                        l.row_top + 36,
                        ui.tr("Aucune application disponible"),
                        Font::Body,
                        SECONDARY,
                    );
                }
                if store_page > 0 {
                    round_button(c, l.previous, Icon::Back, SECONDARY, false);
                }
                if ui.store_has_next() {
                    round_button(c, l.next, Icon::Arrow, SECONDARY, false);
                }
            }
        }
        Some(Modal::PackageReview) => {
            if ui.package_review.is_none() {
                store_detail(c, ui, b);
            } else if let Some(review) = &ui.package_review {
                let l = store_frame(
                    c,
                    ui,
                    b,
                    review.manifest.name.as_str(),
                    if ui.store_busy {
                        ui.tr("OPÉRATION EN COURS")
                    } else {
                        ui.tr("PAQUET SIGNÉ · VÉRIFIÉ")
                    },
                );
                fitted(
                    c,
                    l.body_x,
                    l.bundle_y,
                    l.body_width,
                    review.manifest.bundle.as_str(),
                    Font::Small,
                    SECONDARY,
                );
                let platforms =
                    review
                        .manifest
                        .target
                        .map_or("Affichage classique", |t| match t.surfaces {
                            3 => "Écran compact et fenêtres",
                            2 => "Fenêtres",
                            _ => "Écran compact",
                        });
                fitted(
                    c,
                    l.body_x,
                    l.platform_y,
                    l.body_width,
                    ui.tr(platforms),
                    Font::Small,
                    MINT,
                );
                c.text(
                    l.body_x,
                    l.publisher_y,
                    ui.tr("Empreinte de l’éditeur"),
                    Font::Label,
                    INK,
                );
                let mut fingerprint = [0u8; 64];
                let digits = b"0123456789abcdef";
                for (i, b) in review.publisher.iter().enumerate() {
                    fingerprint[i * 2] = digits[(b >> 4) as usize];
                    fingerprint[i * 2 + 1] = digits[(b & 15) as usize];
                }
                for (i, line) in fingerprint.chunks(32).enumerate() {
                    if let Ok(line) = core::str::from_utf8(line) {
                        c.text(
                            l.body_x,
                            l.fingerprint_y + i as i32 * 22,
                            line,
                            Font::Small,
                            MINT,
                        );
                    }
                }
                c.text(
                    l.body_x,
                    l.permissions_y,
                    ui.tr("Accès demandés"),
                    Font::Label,
                    INK,
                );
                let clip = c.clip();
                c.set_clip(clip.intersection(l.permissions.viewport));
                let mut row = 0;
                for resource in Resource::ALL {
                    if review.manifest.permissions.contains(resource) {
                        let columns = l.permission_columns as i32;
                        let width = l.body_width / columns;
                        let x = l.body_x + (row % columns) * width;
                        let y = l.permissions.viewport.y
                            + (row / columns) * l.permissions.row_height
                            - offset;
                        fitted(
                            c,
                            x,
                            y,
                            width - 10,
                            ui.tr(crate::view_model::resource_name(resource)),
                            Font::Small,
                            SECONDARY,
                        );
                        row += 1;
                    }
                }
                if row == 0 {
                    c.text(
                        l.body_x,
                        l.permissions.viewport.y,
                        ui.tr("Aucun accès sensible"),
                        Font::Caption,
                        SECONDARY,
                    );
                }
                c.set_clip(clip);
                c.text(
                    l.body_x,
                    l.hint_y,
                    ui.tr("Nouveaux accès à autoriser dans Paramètres."),
                    Font::Small,
                    MUTED,
                );
                if review.trusted {
                    round_button(
                        c,
                        l.install,
                        Icon::Arrow,
                        if ui.store_busy { MUTED } else { MINT },
                        !ui.store_busy,
                    );
                    c.text(
                        l.install.x - 6,
                        l.footer_label_y,
                        if review.update {
                            ui.tr("Mettre à jour")
                        } else {
                            ui.tr("Installer")
                        },
                        Font::Small,
                        INK,
                    );
                } else {
                    round_button(
                        c,
                        l.approve,
                        Icon::Shield,
                        if ui.store_busy { MUTED } else { AMBER },
                        !ui.store_busy,
                    );
                    c.text(
                        l.approve.x - 70,
                        l.footer_label_y,
                        ui.tr("Autoriser cet éditeur"),
                        Font::Small,
                        INK,
                    );
                }
            }
        }
        Some(Modal::Application(id)) => super::application::window(c, ui, id, now),
        Some(Modal::Preferences) => security_views::preferences(c, ui, b),
        Some(Modal::Controls) => control_center::controls(c, ui, shell, now, b),
        Some(Modal::Account) => {
            frame(
                c,
                ui,
                b,
                ui.tr("Compte"),
                ui.tr("COMPTE ET CONFIDENTIALITÉ"),
            );
            for (i, (profile, name, line1, line2)) in [
                (
                    Profile::LocalOnly,
                    ui.tr("Sans compte"),
                    ui.tr("Applications et widgets sur cet appareil."),
                    ui.tr("Aucune recherche envoyée au cloud."),
                ),
                (
                    Profile::CloudOptional,
                    ui.tr("Avec G-CLOUD"),
                    ui.tr("Services cloud facultatifs, après connexion."),
                    ui.tr("Chaque envoi demande votre accord."),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let y = 324 + i as i32 * 114;
                let on = ui.desktop.account().profile() == profile;
                round_button(
                    c,
                    Rect::new(42, y + 14, 56, 56),
                    if i == 0 { Icon::Shield } else { Icon::Cloud },
                    if on { MINT } else { MUTED },
                    on,
                );
                c.text(114, y + 4, name, Font::Label, if on { MINT } else { INK });
                c.text(114, y + 34, line1, Font::Small, SECONDARY);
                c.text(114, y + 56, line2, Font::Small, MUTED);
            }
            round_button(c, Rect::new(208, 602, 64, 64), Icon::Cloud, LAVENDER, false);
            centered_fitted(
                c,
                Rect::new(36, 682, 408, 24),
                ui.tr("Connexion G-CLOUD indisponible"),
                Font::Caption,
                SECONDARY,
            );
        }
        Some(Modal::DataSharing) => {
            frame(
                c,
                ui,
                b,
                ui.tr("Données partagées"),
                ui.tr("PARTAGE AVEC VOS WIDGETS"),
            );
            lists::fields(c, ui, shell, None, false, offset);
        }
        Some(Modal::WidgetEditor(None)) => {
            frame(
                c,
                ui,
                b,
                ui.tr("Ajouter un widget"),
                ui.tr("BIBLIOTHÈQUE DE WIDGETS"),
            );
            lists::fields(c, ui, shell, None, true, offset);
        }
        Some(Modal::WidgetEditor(Some(index))) => {
            super::widget_editor::draw(c, ui, shell, index, now, b)
        }
        Some(Modal::OrbitEditor) => super::orbit::editor(c, ui, now, b),
        Some(Modal::AppMenu(app)) => super::app_menu::draw(c, ui, app, now, b),
        Some(Modal::Unavailable(app)) => {
            frame(c, ui, b, ui.app_label(app), ui.tr("APPLICATION SYSTÈME"));
            application_icon(c, ui, Rect::new(200, 350, 80, 80), app, false, Some(b));
            centered_fitted(
                c,
                Rect::new(36, 480, 408, 24),
                ui.catalog_item(app)
                    .map_or(ui.tr("Application"), |r| r.description.as_str()),
                Font::Caption,
                SECONDARY,
            );
            centered_fitted(
                c,
                Rect::new(36, 530, 408, 24),
                ui.tr("Ce service n’est pas encore disponible."),
                Font::Caption,
                MUTED,
            );
        }
        None => {}
    }
}
